import type { AssemblyLimits } from '../assembly.js'
import { measureJson } from '../pandoc/budget.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import { sha256 } from '../projection-files.js'
import type { WriterEvidence } from '../projection.js'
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
  operation: Evidence,
  options: WriterEvidence['options'],
  imageAdapter: boolean,
  assembly?: AssemblyLimits
) {
  const { chapters, input, issues, preparation, budget, receiptBudget, accounting } = operation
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
  const binding = await fingerprint(
    {
      version: 1,
      format: input.format,
      order: input.order,
      referencePolicy: input.referencePolicy,
      metadata: input.metadata,
      reference: options.reference,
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
  // The writer must publish at least one byte. Sidecar digests and sizes are already
  // verified; output-dependent package locations and stderr can still grow.
  const minimumOwner = accounting?.reserve({
    'minimum receipt occurrence and issue indexes': 512 + 256 * chapters.length + 128 * issues.length,
  })
  try {
    for (const ch of chapters)
      minimumOwner?.grow('minimum receipt placement records and content keys', 1024 * ch.media.length)
    const files: Record<string, CompositionFingerprint> = Object.create(null)
    let sidecarBytes = 0
    if (input.format === 'markdown')
      for (const ch of chapters)
        for (const item of ch.media) {
          if (item.filename && !Object.hasOwn(files, item.filename)) {
            files[item.filename] = { sha256: item.sha256!, byteLength: item.byteLength }
            sidecarBytes += item.byteLength
          }
        }
    const minimum = compositionEnvelope(
      operation,
      binding,
      options,
      files,
      { sha256: '0'.repeat(64), byteLength: 1 },
      ''
    )
    measureJson(minimum, { ...receiptBudget, maxInputBytes: receiptBudget.maxInputBytes - sidecarBytes - 1 }, () => {})
  } finally {
    minimumOwner?.release()
  }
  return binding
}

export async function describeComposition(
  operation: Evidence,
  binding: string,
  evidence: WriterEvidence
): Promise<{ receipt: CompositionReceipt; diagnostics: CompositionIssue['diagnostic'][] }> {
  const files: Record<string, CompositionFingerprint> = {}
  for (const [name, data] of Object.entries(evidence.files))
    files[name] = { sha256: await sha256(data, operation.accounting), byteLength: data.length }
  return compositionEnvelope(operation, binding, evidence.options, files, evidence.artifact, evidence.writerStderr)
}

function compositionEnvelope(
  { chapters, input, issues, preparation }: Evidence,
  binding: string,
  options: WriterEvidence['options'],
  files: Record<string, CompositionFingerprint>,
  artifact: CompositionFingerprint,
  writerStderr: string
): { receipt: CompositionReceipt; diagnostics: CompositionIssue['diagnostic'][] } {
  const assets: CompositionReceipt['assets'] = {}
  const occurrences = chapters.map((ch) => {
    const media = ch.media.map(({ locations, ...placement }) => {
      const { sha256, mediaType, byteLength } = placement
      const assetKey = sha256 && mediaType ? mediaType + ':' + sha256 : null
      if (assetKey && !assets[assetKey])
        assets[assetKey] = { sha256: sha256!, mediaType: mediaType!, byteLength, locations }
      return { ...placement, assetKey }
    })
    return { ...ch.receipt, media }
  })
  return {
    receipt: {
      kind: 'composition',
      version: 1,
      binding,
      format: input.format,
      order: input.order,
      referencePolicy: input.referencePolicy,
      metadata: input.metadata,
      occurrences,
      issues,
      counts: countIssues(issues),
      preparation,
      runtime: { pandoc: '3.9', engine: chapters[0].versions },
      options,
      artifact,
      assets,
      files,
      writerStderr,
    },
    diagnostics: issues.map((i) => i.diagnostic),
  }
}
