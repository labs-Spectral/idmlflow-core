import type { AssemblyLimits } from '../assembly.js'
import { measureJson } from '../pandoc/budget.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import { sha256 } from '../projection-files.js'
import type { PreparedWriter, WriterEvidence } from '../projection.js'
import type { RuntimeAccounting } from '../runtime-accounting.js'
import { fingerprint } from './budget.js'
import type { PreparedChapter } from './chapter.js'
import type { CapturedRequest } from './request.js'
import type {
  CompositionCounts,
  CompositionFingerprint,
  CompositionIssue,
  CompositionPreparation,
  CompositionReceipt,
} from './types.js'

interface Evidence {
  chapters: PreparedChapter[]
  input: CapturedRequest
  issues: CompositionIssue[]
  preparation: CompositionPreparation
  budget: PandocAstBudget
  receiptBudget: PandocAstBudget
  accounting?: RuntimeAccounting
}

export function countIssues(issues: CompositionIssue[]): CompositionCounts {
  const byCode: Record<string, number> = Object.create(null)
  const counts = { info: 0, warnings: 0, corrections: 0, blockers: 0, byCode }
  for (const issue of issues) {
    if (issue.kind === 'info') counts.info++
    else if (issue.kind === 'warning') counts.warnings++
    else if (issue.kind === 'correction') counts.corrections++
    else counts.blockers++
    const code = issue.diagnostic.code
    byCode[code] = (byCode[code] ?? 0) + 1
  }
  return counts
}

export async function eligibilityBinding(
  { chapters, input, issues, preparation, budget, receiptBudget, accounting }: Evidence,
  reference: PreparedWriter['reference'],
  imageAdapter: boolean,
  assembly?: AssemblyLimits
) {
  const identities = chapters.map(({ receipt: r, media, astSha256, limits: nativeLimits, versions }) => ({
    id: r.id,
    source: r.source,
    scope: r.scope,
    scopeSha256: r.scopeSha256,
    mappingSha256: r.mappingSha256,
    callerProvenance: r.callerProvenance,
    reads: r.reads,
    media,
    astSha256,
    nativeLimits,
    versions,
  }))
  // Even an empty writer body cannot publish if its already-known receipt and
  // linked sidecars exceed the output ceiling. Package locations arrive at write time.
  let sidecarBytes = 0
  const sidecars = new Set<string>()
  for (const ch of chapters)
    for (const item of ch.media) {
      if (input.format === 'markdown' && item.filename && !sidecars.has(item.filename)) {
        sidecars.add(item.filename)
        sidecarBytes += item.byteLength
      }
    }
  measureJson(
    { occurrences: chapters.map((c) => ({ ...c.receipt, media: c.media })), issues, preparation },
    {
      ...receiptBudget,
      maxInputBytes: receiptBudget.maxInputBytes - sidecarBytes - 1,
    },
    () => {}
  )
  return fingerprint(
    {
      version: 1,
      format: input.format,
      order: input.order,
      referencePolicy: input.referencePolicy,
      metadata: input.metadata,
      reference,
      styles: [...(input.styles?.values() ?? [])],
      directory: input.directory ?? null,
      imageConversion: preparation.imageRecipe,
      imageAdapter,
      budget,
      preparation,
      assembly: assembly ?? null,
      chapters: identities,
      issues,
    },
    receiptBudget,
    accounting
  )
}

export async function describeComposition(
  { chapters, input, issues, preparation, accounting }: Evidence,
  binding: string,
  evidence: WriterEvidence
): Promise<{ receipt: CompositionReceipt; diagnostics: CompositionIssue['diagnostic'][] }> {
  const files: Record<string, CompositionFingerprint> = {}
  for (const [name, data] of Object.entries(evidence.files))
    files[name] = { sha256: await sha256(data, accounting), byteLength: data.length }
  const assets: CompositionReceipt['assets'] = {}
  for (const ch of chapters) {
    ch.receipt.media = ch.media.map(({ locations, ...placement }) => {
      const { sha256, mediaType, byteLength } = placement
      const assetKey = sha256 && mediaType ? mediaType + ':' + sha256 : null
      if (assetKey && !assets[assetKey])
        assets[assetKey] = { sha256: sha256!, mediaType: mediaType!, byteLength, locations }
      return { ...placement, assetKey }
    })
  }
  return {
    receipt: {
      kind: 'composition',
      version: 1,
      binding,
      format: input.format,
      order: input.order,
      referencePolicy: input.referencePolicy,
      metadata: input.metadata,
      occurrences: chapters.map((c) => c.receipt),
      issues,
      counts: countIssues(issues),
      preparation,
      runtime: { pandoc: '3.9', engine: chapters[0].versions },
      options: evidence.options,
      artifact: evidence.artifact,
      assets,
      files,
      writerStderr: evidence.writerStderr,
    },
    diagnostics: issues.map((i) => i.diagnostic),
  }
}
