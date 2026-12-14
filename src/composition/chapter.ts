import { isContract, type ImageConversionPolicy, type Limits, type Output } from '../generated/contracts.js'
import type { AssemblySource } from '../assembly.js'
import type { IdmlClient, ResponseLease } from '../client.js'
import type { ProjectedMedia, WriterScope } from '../projection.js'
import { qualifiedProjection } from '../projection.js'
import type { PandocAstPort } from '../pandoc/port.js'
import type { RetainedDerivatives } from '../projection-images.js'
import type { ImageConversionPort } from '../images/types.js'
import { snapshotPandocAst } from '../pandoc/validate.js'
import { chargeSnapshot, snapshotJson } from '../pandoc/budget.js'
import { fixedByteView } from '../wasm/bytes.js'
import { sha256 } from '../projection-files.js'
import { fingerprint, invalid, integrity, limit } from './budget.js'
import { ObservedHost } from './resources.js'
import { qualifyBody } from './ast.js'
import { canonicalManifest, type CapturedRequest } from './request.js'
import type { CompositionChapterReceipt } from './types.js'
import type { PandocAstBudget } from '../pandoc/types.js'

interface ChapterContext {
  client: IdmlClient
  port: PandocAstPort
  input: CapturedRequest
  scope: WriterScope
  budget: PandocAstBudget
  assemblies: AssemblySource[]
  observers: ObservedHost[]
  responses: ResponseLease[]
  spendSource: (n: number) => void
  spendRead: (n: number) => void
  countRead: (n: number) => void
  astLeft: { bytes: number; nodes: number }
  nativeLimits?: Limits
  images?: ImageConversionPort
  imageRecipe: ImageConversionPolicy | null
  derivatives: RetainedDerivatives
}
export async function prepareChapter(position: number, context: ChapterContext) {
  const {
    client,
    port,
    input,
    scope,
    budget,
    assemblies,
    observers,
    responses,
    spendSource,
    spendRead,
    countRead,
    astLeft,
    nativeLimits,
    images,
    imageRecipe,
  } = context
  const { signal, accounting, writerInput } = scope
  const chapter = input.chapters[position]
  const selected = await chapter.select(assemblies, signal, accounting)
  signal.throwIfAborted()
  const host = new ObservedHost(
    selected.entries,
    selected.read,
    spendRead,
    countRead,
    budget,
    accounting,
    scope.verification
  )
  observers.push(host)
  const opened = await selected.openInput(signal)
  let document: Output.DocumentId | undefined
  let limits: Limits | undefined
  let source: CompositionChapterReceipt['source']
  const diagnostics: Output.Diagnostic[] = []
  const retained = (lease: ResponseLease) => responses.push(lease)
  try {
    const temporary = accounting?.reserve({})
    try {
      signal.throwIfAborted()
      const { bytes, manifest, documentPath, limits: requested, resourceHost } = opened
      if (
        (documentPath !== undefined && documentPath !== selected.member.relativePath) ||
        resourceHost !== selected.host
      )
        throw integrity('Opened document differs from the selected resource scope')
      limits = requested ? { ...requested } : nativeLimits
      if (!limits || !isContract('Limits', limits)) throw invalid('Expected effective native document limits')
      if (nativeLimits)
        for (const k of Object.keys(nativeLimits) as (keyof Limits)[]) {
          limits[k] = Math.min(limits[k], nativeLimits[k])
        }
      const view = fixedByteView(bytes)
      if (!view) throw invalid('Expected IDML source bytes')
      if (view.length > limits.maxPackageBytes) throw limit('IDML exceeds the native document budget')
      spendSource(view.length)
      temporary?.grow('composition immutable source', view.length)
      const owned = new Uint8Array(view)
      // The observed host and native open use the same captured manifest. Detect drift
      // even when an integrator returns an independently constructed open descriptor.
      const captured = snapshotJson(manifest, budget, chargeSnapshot(temporary)).snapshot
      if (!isContract('ResourceManifest', captured)) throw invalid('Invalid opened manifest')
      if (
        (await fingerprint(canonicalManifest(captured), budget, accounting)) !==
        (await fingerprint(selected.entries, budget, accounting))
      )
        throw integrity('Opened manifest differs from the selected manifest')
      const digest = await sha256(owned, accounting)
      source = { ...selected.member, sha256: digest, byteLength: owned.length }
      const result = await client.open(
        {
          bytes: owned,
          manifest: selected.entries,
          documentPath: selected.member.relativePath,
          limits,
          resourceHost: host,
        },
        { signal, retainResponse: retained }
      )
      document = result.value
      for (const d of result.diagnostics) diagnostics.push(d)
    } finally {
      temporary?.release()
      opened.release()
    }
    const editorial = await client.buildEditorial(document, {}, { signal, retainResponse: retained })
    const mapped = await client.applyMappingWith(
      editorial.value,
      { profile: chapter.profile, references: 'keep-text' },
      { signal, retainResponse: retained }
    )
    const target = {
      format: input.format,
      requireQualifiedMediaPath: chapter.scope === 'shared',
      ...(imageRecipe && { imageConversion: imageRecipe }),
    }
    const qualified = await qualifiedProjection(
      client,
      mapped.value,
      target,
      port,
      budget,
      signal,
      retained,
      host,
      images,
      writerInput,
      accounting,
      context.derivatives
    )
    host.assertValid()
    const { projection, versions } = qualified
    if (projection.receipt.sourceHash !== source.sha256 || projection.receipt.target.format !== scope.format)
      throw integrity('Native qualification differs from the selected source or writer')
    const ast = snapshotPandocAst(
      projection.ast,
      {
        ...budget,
        maxInputBytes: Math.min(astLeft.bytes, budget.maxInputBytes),
        maxNodes: Math.min(astLeft.nodes, budget.maxNodes),
      },
      (bytes, nodes) => {
        astLeft.bytes -= bytes
        astLeft.nodes -= nodes
        chargeSnapshot(writerInput)?.(bytes, nodes)
      }
    )
    const astSha256 = await fingerprint(ast.document, budget, accounting)
    const prefix = qualifyBody(ast.document, position, writerInput)
    for (const list of [editorial.diagnostics, mapped.diagnostics, qualified.diagnostics])
      for (const d of list) diagnostics.push(d)
    const { mapped: _mapped, ...listAnalysis } = projection.receipt.listAnalysis
    const receipt: CompositionChapterReceipt = {
      id: chapter.id,
      position,
      source,
      scope: chapter.scope,
      nativeLimits: limits,
      scopeSha256: await fingerprint(selected.entries, budget, accounting),
      nativeProfileHash: projection.receipt.profileHash,
      mappingSha256: await fingerprint(chapter.profile, budget, accounting),
      callerProvenance: chapter.callerProvenance,
      notes: projection.receipt.paragraphs
        .filter((p) => p.note)
        .map(({ note, placement, source }) => ({ note, placement, source })),
      listAnalysis,
      reads: [],
      media: [],
      diagnostics,
    }
    return {
      receipt,
      astSha256,
      astBytes: ast.bytes,
      media: [] as ProjectedMedia[],
      blocks: ast.document.blocks,
      prefix,
      qualified,
      host,
      versions,
      limits,
    }
  } finally {
    if (document) {
      try {
        await client.release(document)
      } catch (error) {
        if (!signal.aborted) throw error
      }
    }
  }
}
export type PreparedChapter = Awaited<ReturnType<typeof prepareChapter>>
