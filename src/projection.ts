import { checkFilename } from './pandoc/resources.js'
import { ComposedOffice } from './composed-office.js'
import type { IdmlClient, ResponseLease } from './client.js'
import { isContract, type MappedId, type MathSupplement, type Output, type ProjectionTarget } from './generated/contracts.js'
import type { ImageConversionPort } from './images/types.js'
import { supplyPreparedImages, type DerivativeFiles, type RetainedDerivatives } from './projection-images.js'
import type { ResourceHost } from './resource-host.js'
import { effectiveBudget, chargeSnapshot, measureJson, snapshotJson, utf8Length } from './pandoc/budget.js'
import { failure } from './pandoc/error.js'
import type { PandocAstBudget, PandocAstFormat, PandocAstPort } from './pandoc/port.js'
import { snapshotPandocAst, validateOwnedPandocAst } from './pandoc/validate.js'
import { writerMimeTypes } from './pandoc/types.js'
import { omitEmptyMarkdownParagraphs } from './pandoc/markdown-paragraphs.js'
import type { RuntimeAccounting, RuntimeLease } from './runtime-accounting.js'
import { fixedByteView } from './wasm/bytes.js'
import { prepareWriterDocument, projectionFiles, rebaseMarkdownSidecars, sha256, verifyPackage, verifyReference } from './projection-files.js'
import { repairNoteImages } from './docx/note-images.js'
import { prepareDocxNotes, finalizeDocxNotes } from './docx/notes.js'
import { finalizeWordStyles, WordStylePlan } from './docx/styles.js'
import { captureWordStyleNames, type WordStyleName, type WordStyleReceipt } from './docx/style-names.js'
import { prepareWordReference } from './docx/writer-reference.js'
import { editDocxPackage } from './docx/package.js'
import capabilities from './pandoc/writer-policy.json' with { type: 'json' }
import type WriterPolicy from './pandoc/writer-policy.json'

export type ProjectedMedia = Omit<Output.ProjectionResource, 'bytes'> & {
  originalPath: string | null
  filename: string | null
  byteLength: number
  location: string | null
  /** All package entries containing these verified bytes. A unique location is also available above. */
  locations: string[]
  disposition: 'linked' | 'embedded' | 'placeholder'
}

export interface ProjectionOptions {
  /** The caller owns this adapter and its disposal. */
  imageConversion?: ImageConversionPort
  wordStyleNames?: readonly WordStyleName[]
  /** Publish linked Markdown media under `media/` using the usual generated basenames. */
  markdownMediaDirectory?: 'media'
  budget: PandocAstBudget
  accounting?: RuntimeAccounting
  /** Internal handoff across the composed runtime’s final native release. */
  retainArtifact?: (lease: RuntimeLease) => void
  referenceDoc?: { filename: string; bytes: Uint8Array; sha256?: string }
  signal?: AbortSignal
}
type Receipt = Output.ProjectionReceipt & {
  runtime: { pandoc: '3.9'; engine: Output.Versions }
  media: ProjectedMedia[]
  artifact: { sha256: string; byteLength: number }
  writerStderr: string
  options: {
    budget: PandocAstBudget
    writer: typeof WriterPolicy[PandocAstFormat]
    reference: { originalPath: string; filename: string; sha256: string } | null
    docx?: WordStyleReceipt
  }
  capabilities: Output.ProjectionCapability[]
}
export interface ProjectedArtifact {
  bytes: Uint8Array<ArrayBuffer>
  mimeType: string
  format: PandocAstFormat
  receipt: Receipt
  diagnostics: Output.Diagnostic[]
  /** Verified sidecars to persist alongside Markdown. Binary writers embed their media. */
  files: Readonly<Record<string, Uint8Array<ArrayBuffer>>>
}

export function captureMarkdownMediaDirectory(value: unknown): ProjectionOptions['markdownMediaDirectory'] {
  if (value !== undefined && value !== 'media')
    throw failure('invalid_contract', 'pandoc.resources', 'Expected markdownMediaDirectory to be "media" or undefined')
  return value
}

export async function qualifyMath(preparation: Pick<Output.ProjectionPreparation, 'id' | 'generation' | 'modelHash' | 'profileHash' | 'mathRequests'>,
  port: PandocAstPort, budget: PandocAstBudget, signal: AbortSignal, accounting?: RuntimeAccounting, supplementsOwner?: RuntimeLease) {
  if (preparation.mathRequests.length > budget.maxNodes) throw failure('limit_exceeded', 'pandoc.math', 'Too many mathematical requests')
  const supplements: MathSupplement[] = []
  let left = budget.maxInputBytes
  for (const request of preparation.mathRequests) {
    signal.throwIfAborted()
    const { occurrence, mathml } = request
    if (mathml.length > left || utf8Length(mathml) > left) throw failure('limit_exceeded', 'pandoc.math', 'MathML exceeds projection budget')
    const identity = [occurrence.source, occurrence.index, occurrence.placement]
    const equation = accounting?.reserve({})
    let returned: RuntimeLease | undefined
    try {
      if (equation) measureJson(identity, budget, chargeSnapshot(equation)!)
      const sourceId = JSON.stringify(identity)
      const result = await port.convertMathMl({ sourceId, mathmlSha256: occurrence.mathmlHash, mode: occurrence.mode === 'block' ? 'display' : 'inline', mathml }, signal, accounting && { accounting, retain: lease => { returned = lease } })
      signal.throwIfAborted()
      if (result.status !== 'converted') throw failure('unsupported_rule', 'pandoc.math', result.diagnostic, occurrence.source.part)
      const { converter, runtimeVersion, tex } = result
      if (converter !== 'pandoc' || runtimeVersion !== '3.9') throw failure('incompatible_version', 'pandoc.math', 'Unqualified mathematical converter', occurrence.source.part)
      if (typeof tex !== 'string' || tex.length > left) throw failure('limit_exceeded', 'pandoc.math', 'Mathematical supplements exceed budget')
      left -= utf8Length(tex)
      if (left < 0) throw failure('limit_exceeded', 'pandoc.math', 'Mathematical supplements exceed budget')
      supplementsOwner?.grow('mathematical supplement', 512 + 2 * tex.length)
      supplements.push({
        preparation: preparation.id, generation: preparation.generation, modelHash: preparation.modelHash, profileHash: preparation.profileHash, occurrence,
        status: 'qualified', converter, converterVersion: runtimeVersion, tex, diagnostics: request.diagnostics
      })
    } finally { returned?.release(); equation?.release() }
  }
  return supplements
}

export async function qualifiedProjection(client: IdmlClient, mapped: MappedId, target: ProjectionTarget, port: PandocAstPort,
  budget: PandocAstBudget, signal: AbortSignal, retain: (lease: ResponseLease) => void, resources: ResourceHost,
  images?: ImageConversionPort, owner?: RuntimeLease, accounting?: RuntimeAccounting, shared?: RetainedDerivatives) {
  let preparedLease: ResponseLease | undefined
  const prepared = await client.preparePandoc(mapped, target, { signal, retainResponse: lease => { retain(lease); preparedLease = lease } })
  const preparation = prepared.value
  let math: RuntimeLease | undefined
  let succeeded = false
  try {
    const derivatives = await supplyPreparedImages(client, preparation, resources, images, budget, signal, owner, accounting, shared)
    math = accounting?.reserve({})
    const supplements = await qualifyMath(preparation, port, budget, signal, accounting, math)
    if (math) measureJson(supplements, { maxNodes: Number.MAX_SAFE_INTEGER, maxDepth: Number.MAX_SAFE_INTEGER, maxInputBytes: Number.MAX_SAFE_INTEGER }, (bytes, nodes) =>
      math!.grow('native supplement request and wire', 8 * bytes + 128 * nodes))
    const final = await client.toPandoc(preparation.id, supplements, { signal, retainResponse: retain })
    math?.release()
    preparedLease?.keep(preparation.id, prepared.diagnostics)
    succeeded = true
    return { resourceHost: resources, derivatives, projection: final.value, generation: preparation.generation, versions: final.versions, diagnostics: [...prepared.diagnostics, ...final.diagnostics] }
  } finally {
    math?.release()
    // Cancellation of a native job may already have invalidated the entire Worker generation.
    try { await client.releaseStage({ kind: 'preparation', id: preparation.id }) }
    catch (error) { if (succeeded) throw error }
  }
}

export async function projectDocument(client: IdmlClient, mapped: MappedId, target: ProjectionTarget, port: PandocAstPort,
  resources: ResourceHost, options: ProjectionOptions): Promise<ProjectedArtifact> {
  const images = options.imageConversion
  if (!images) return projectWithCapturedStyles(client, mapped, target, port, resources, options)
  const capture = options.accounting?.reserve({})
  try {
    const owned = snapshotJson(target, effectiveBudget(options.budget), chargeSnapshot(capture)).snapshot as ProjectionTarget
    return await projectWithCapturedStyles(client, mapped, owned, port, resources, options, undefined, images)
  } finally { capture?.release() }
}

export async function projectWithCapturedStyles(client: IdmlClient, mapped: MappedId, target: ProjectionTarget, port: PandocAstPort,
  resources: ResourceHost, options: ProjectionOptions, captured?: ReadonlyMap<string, WordStyleName>, images?: ImageConversionPort): Promise<ProjectedArtifact> {
  const leases: ResponseLease[] = []
  try {
    if (images) {
      if (target.imageConversion != null && !isContract('ImageConversionPolicy', target.imageConversion))
        throw failure('unsupported_rule', 'pandoc.resources', 'Unsupported image conversion policy')
      target.imageConversion ??= 'tiff-to-png-v1'
    }
    return await writeProjection(target, port, resources, options, (budget, signal, owner) =>
      qualifiedProjection(client, mapped, target, port, budget, signal, lease => leases.push(lease), resources,
        images, owner, options.accounting), captured)
  } finally {
    for (const lease of leases) lease.release()
  }
}

// Both hosts finish native preparation before exporting this qualified projection.
export async function writeProjection(target: ProjectionTarget, port: PandocAstPort, resources: ResourceHost, options: ProjectionOptions,
  finish: (budget: PandocAstBudget, signal: AbortSignal, owner?: RuntimeLease) => Promise<Omit<Awaited<ReturnType<typeof qualifiedProjection>>, 'derivatives' | 'resourceHost'> & { derivatives?: DerivativeFiles }>, captured?: ReadonlyMap<string, WordStyleName>): Promise<ProjectedArtifact> {
  let native: Awaited<ReturnType<typeof finish>>
  return withPreparedWriter(target, port, options, async ({ budget, signal, writerInput, verification, format, accounting }) => {
    native = await finish(budget, signal, writerInput)
    const { projection, derivatives, generation } = native
    signal.throwIfAborted()
    if (projection.receipt.target.format !== format) throw failure('invalid_contract', 'pandoc.export', 'Projection target changed during preparation')
    return {
      ast: projection.ast, metadata: projection.receipt.target.metadata, paragraphs: projection.receipt.paragraphs,
      capabilities: projection.capabilities, resourceCount: projection.resources.length,
      resolveFiles: (remaining, slots) => projectionFiles(projection.resources, resources, generation, format,
        remaining, slots, signal, writerInput, accounting, verification, derivatives),
    }
  }, ready => ready.write(({ media, artifact, writerStderr, options }) => ({
    receipt: { ...native.projection.receipt, runtime: { pandoc: '3.9', engine: native.versions }, media, artifact,
      writerStderr, options, capabilities: native.projection.capabilities },
    diagnostics: native.diagnostics,
  })), 'single', captured)
}

export interface VerifiedWriterFiles {
  files: Record<string, Uint8Array<ArrayBuffer>>
  paths: Map<string, string>
  media: ProjectedMedia[]
}
export interface WriterSource {
  ast: unknown
  metadata: Output.ProjectionTarget['metadata']
  paragraphs: Iterable<Pick<Output.ProjectionReceipt['paragraphs'][number], 'source' | 'note'>>
  capabilities: Iterable<Output.ProjectionCapability>
  resourceCount: number
  resolveFiles(remainingBytes: number, fileSlots: number): Promise<VerifiedWriterFiles>
}
export interface WriterScope {
  referenceBytes: number
  format: PandocAstFormat
  budget: PandocAstBudget
  signal: AbortSignal
  writerInput?: RuntimeLease
  verification?: RuntimeLease
  accounting?: RuntimeAccounting
}
export interface WriterEvidence {
  artifact: Receipt['artifact']
  options: Receipt['options']
  media: ProjectedMedia[]
  files: ProjectedArtifact['files']
  writerStderr: string
}
export interface PreparedWriter {
  readonly receiptOptions: Receipt['options']
  reference: Receipt['options']['reference']
  write<R>(describe: (evidence: WriterEvidence) => {receipt: R; diagnostics: Output.Diagnostic[]} | Promise<{receipt: R; diagnostics: Output.Diagnostic[]}>):
    Promise<Omit<ProjectedArtifact, 'receipt'> & {receipt: R}>
}

async function captureWriterReference(input: NonNullable<ProjectionOptions['referenceDoc']>, scope: WriterScope,
  referencePolicy?: ComposedOffice) {
  const {format, budget, signal, writerInput, verification, accounting} = scope
  const view = fixedByteView(input.bytes)
  const { filename: originalPath, sha256: expectedHash } = input
  if (originalPath.length > budget.maxInputBytes) throw failure('limit_exceeded', 'pandoc.resources', 'Reference filename exceeds budget')
  if (!['odt', 'docx'].includes(format) || !originalPath?.toLowerCase().endsWith('.' + format)) throw failure('unsupported_rule', 'pandoc.resources', 'Reference document must match its Office writer')
  const length = view?.byteLength
  if (!view || !length) throw failure('invalid_contract', 'pandoc.resources', 'Expected reference document bytes')
  if (length > budget.maxInputBytes) throw failure('limit_exceeded', 'pandoc.resources', 'Reference document exceeds input budget')
  writerInput?.grow('Office reference snapshot', length)
  const bytes = new Uint8Array(view)
  const hash = await sha256(bytes, accounting)
  if (expectedHash !== undefined && expectedHash !== hash) throw failure('asset_integrity', 'pandoc.resources', 'Reference document hash mismatch')
  const docxReference = await verifyReference(bytes, format, budget, signal, originalPath, accounting, verification, referencePolicy)
  const filename = 'ref-' + hash + '.' + format
  return { reference: { originalPath, filename, sha256: hash }, referenceDoc: { filename, bytes }, docxReference }
}

export function admitWriterContent(format: PandocAstFormat, paragraphs: WriterSource['paragraphs'], features: WriterSource['capabilities']) {
  const policy = capabilities[format]
  for (const p of paragraphs) {
    if (p.note && !policy.noteKinds.includes(p.note)) throw failure('unsupported_rule', 'pandoc.export', 'Writer cannot preserve native ' + p.note + ' kind', p.source.part)
  }
  for (const c of features) {
    if (c.outputs[format]?.representation === 'notProjected' && c.ast !== 'notProjected') throw failure('unsupported_rule', 'pandoc.export', 'Writer cannot preserve ' + c.construction)
  }
}

function admitWriterFeatures(source: WriterSource, {format, budget, verification}: WriterScope) {
  const policy = capabilities[format]
  const standardKeys: readonly string[] = policy.metadata.standardKeys
  const metadata = new Map<string, string>()
  for (const [key, value] of Object.entries(source.metadata)) {
    if (value.kind !== 'MetaString' || value.kind !== policy.metadata.valueKind ||
        !(standardKeys.includes(key) || policy.metadata.namedCustomProperties)) {
      throw failure('unsupported_rule', 'pandoc.export', 'Writer cannot preserve requested metadata: ' + key + ' (' + value.kind + ')')
    }
    verification?.grow('metadata verification entry', 128)
    metadata.set(key, value.value)
  }
  admitWriterContent(format, source.paragraphs, source.capabilities)
  if (source.resourceCount > budget.maxNodes) throw failure('limit_exceeded', 'pandoc.resources', 'Too many media occurrences')
  return metadata
}

// The callbacks borrow the operation's leases. Checking eligibility ends in
// use() without invoking write(); publication and the receipt belong to write().
export async function withPreparedWriter<T>(target: Pick<ProjectionTarget, 'format'>, port: PandocAstPort, options: ProjectionOptions,
  gather: (scope: WriterScope) => Promise<WriterSource>, use: (writer: PreparedWriter) => Promise<T>,
  mode: 'composed' | 'single' = 'composed', captured?: ReadonlyMap<string, WordStyleName>): Promise<T> {
  const markdownMediaDirectory = captureMarkdownMediaDirectory(options.markdownMediaDirectory)
  const format = target.format
  if (!format || !['markdown', 'docx', 'odt', 'epub'].includes(format) || format === 'ast') throw failure('unsupported_rule', 'pandoc.export', 'Select an editorial writer')
  const budget = Object.freeze(effectiveBudget(options.budget, port.budget && effectiveBudget(port.budget)))
  const signal = options.signal ?? new AbortController().signal
  signal.throwIfAborted()
  const accounting = options.accounting
  const writerInput = accounting?.reserve({})
  const publication = accounting?.reserve({})
  const verification = accounting?.reserve({})
  let returned: RuntimeLease | undefined
  let handedOff = false
  try {
    const wordNames = captured ?? captureWordStyleNames(options.wordStyleNames, format, budget, verification)
    const composed = mode === 'composed'
    const referencePolicy = composed && (format === 'odt' || format === 'docx') ? new ComposedOffice(true, verification) : undefined
    const scope = {format, budget, signal, writerInput, verification, accounting, referenceBytes: 0}
    const input = options.referenceDoc
    const capturedReference = input && await captureWriterReference(input, scope, referencePolicy)
    const reference = capturedReference?.reference ?? null
    const docxReference = capturedReference?.docxReference
    let referenceDoc = capturedReference?.referenceDoc
    scope.referenceBytes = referenceDoc?.bytes.byteLength ?? 0
    const source = await gather(scope)
    signal.throwIfAborted()
    const policy = capabilities[format]
    const metadata = admitWriterFeatures(source, scope)
    const snapshot = snapshotPandocAst(source.ast, budget, chargeSnapshot(writerInput))
    if (format === 'markdown') omitEmptyMarkdownParagraphs(snapshot.document)
    let remaining = budget.maxInputBytes - (referenceDoc?.bytes.byteLength ?? 0)
    if (snapshot.bytes > remaining) throw failure('limit_exceeded', 'pandoc.export', 'Final AST and reference exceed input budget')
    const slots = budget.maxFiles - (referenceDoc ? 1 : 0)
    const { files, paths, media } = await source.resolveFiles(remaining - snapshot.bytes, slots)
    if (composed) {
      let count = 0
      for (const name in files) if (Object.hasOwn(files, name)) {
        if (++count > slots) throw failure('limit_exceeded', 'pandoc.resources', 'Too many prepared writer files')
        checkFilename(name)
        if (!fixedByteView(files[name]))
          throw failure('invalid_contract', 'pandoc.resources', 'Invalid prepared writer file', name)
      }
      for (const name of paths.values()) if (!Object.hasOwn(files, name))
        throw failure('invalid_contract', 'pandoc.resources', 'Missing prepared writer file', name)
      if (media.length !== source.resourceCount)
        throw failure('invalid_contract', 'pandoc.resources', 'Prepared media differs from the placement count')
    }
    const rebasedSidecars = format === 'markdown' && markdownMediaDirectory
      ? rebaseMarkdownSidecars(markdownMediaDirectory, files, paths, media, publication, accounting)
      : undefined
    const wordStyles = format === 'docx' ? new WordStylePlan(wordNames, docxReference, verification) : undefined
    const styles = prepareWriterDocument(snapshot.document, paths, format, format === 'markdown' ? writerInput : verification, wordStyles, composed)
    const notes = format === 'docx' ? prepareDocxNotes(snapshot.document, verification, docxReference) : undefined
    if (referenceDoc && docxReference && wordStyles && notes) {
      const adapted = await prepareWordReference(referenceDoc.bytes, docxReference, wordStyles,
        notes.count ? notes.nativeParagraph : undefined, budget, signal, accounting, writerInput)
      if (adapted !== referenceDoc.bytes) {
        remaining += referenceDoc.bytes.length - adapted.length
        referenceDoc = { filename: 'ref-' + await sha256(adapted, accounting) + '.docx', bytes: adapted }
      }
    }
    if (composed && referenceDoc && Object.hasOwn(files, referenceDoc.filename))
      throw failure('invalid_contract', 'pandoc.resources', 'Reference and media share a writer filename', referenceDoc.filename)
    if (format === 'odt' && styles.size && !referenceDoc) throw failure('unsupported_rule', 'pandoc.export', 'Named ODT styles require a matching reference document')
    if (format === 'odt') referencePolicy?.verifyStyles(styles)
    for (const bytes of Object.values(files)) remaining -= bytes.length
    if (remaining < 1) throw failure('limit_exceeded', 'pandoc.export', 'No input budget left for final AST')
    validateOwnedPandocAst(snapshot.document, { ...budget, maxInputBytes: remaining })
    signal.throwIfAborted()
    // Markdown uses textual file links. Its sidecars stay private until publication,
    // independently of an injected provider's transfer or mutation policy.
    const sidecars = format === 'markdown' ? rebasedSidecars ?? Object.entries(files) : []
    const sidecarBytes = sidecars.reduce((sum, [, bytes]) => sum + bytes.length, 0)
    if (sidecarBytes >= budget.maxOutputBytes) throw failure('limit_exceeded', 'pandoc.export', 'Markdown sidecars exceed output budget')
    function receiptOptions(): Receipt['options'] {
      if (verification) measureJson(policy, { ...budget, maxInputBytes: budget.maxOutputBytes }, chargeSnapshot(verification)!)
      return { budget, writer: structuredClone(policy), reference, ...(wordStyles && { docx: wordStyles.receipt() }) }
    }
    let available = true
    const exportPrepared: PreparedWriter['write'] = async describe => {
      signal.throwIfAborted()
      publication?.grow('Markdown sidecars', sidecarBytes)
      const linkedFiles = Object.fromEntries(sidecars.map(([name, bytes]) => [name, bytes.slice()]))
      const result = await port.exportAst(snapshot.document, format, { files, referenceDoc, budget, signal },
        accounting && { accounting, retain: lease => { returned = lease } })
      const view = fixedByteView(result.bytes)
      const { runtimeVersion, stderr, mimeType } = result
      signal.throwIfAborted()
      if (runtimeVersion !== '3.9') throw failure('incompatible_version', 'pandoc.export', 'Unexpected writer runtime')
      if (typeof stderr !== 'string') throw failure('invalid_contract', 'pandoc.export', 'Expected writer stderr text')
      if (mimeType !== writerMimeTypes[format]) throw failure('invalid_contract', 'pandoc.export', 'Unexpected writer content type')
      const length = view?.byteLength
      if (!view || !length) throw failure('conversion_failed', 'pandoc.export', 'Expected writer output bytes')
      if (length > budget.maxOutputBytes - sidecarBytes || stderr.length > budget.maxOutputBytes - length ||
        utf8Length(stderr) > budget.maxOutputBytes - length) throw failure('limit_exceeded', 'pandoc.export', 'Writer output exceeds budget')
      // Injected providers transfer their result to this boundary through their structural DTO.
      if (accounting && !returned) returned = accounting.reserve({ 'supplied writer result': length + 2 * stderr.length })
      writerInput?.release()
      verification?.grow('retained writer stderr', 2 * stderr.length)
      let bytes: Uint8Array<ArrayBuffer>
      if (wordStyles) {
        const raw = accounting?.reserve({ 'owned DOCX writer result': length })
        try {
          const original = new Uint8Array(view)
          returned?.release()
          bytes = await editDocxPackage(original, budget, signal, accounting, publication,
            async parts => {
              if (notes?.count) {
                await finalizeDocxNotes(parts, notes, verification)
                if (composed && media.some(item => item.filename)) await repairNoteImages(parts, verification)
              }
              await finalizeWordStyles(parts, wordStyles)
            })
        } finally { raw?.release() }
      } else {
        publication?.grow('published artifact copy', length)
        bytes = new Uint8Array(view)
        returned?.release()
      }
      const finalLength = bytes.length
      if (utf8Length(stderr) > budget.maxOutputBytes - finalLength - sidecarBytes)
        throw failure('limit_exceeded', 'pandoc.export', 'Final writer output and stderr exceed budget')
      await verifyPackage(bytes, format, media, styles, budget, signal, metadata, accounting, verification, wordStyles,
        referencePolicy && new ComposedOffice(false, verification))
      const artifact = { sha256: await sha256(bytes, accounting), byteLength: finalLength }
      signal.throwIfAborted()
      const envelope = await describe({
        media, artifact, writerStderr: stderr, files: linkedFiles,
        options: receiptOptions(),
      })
      const metaBudget = { ...budget, maxInputBytes: budget.maxOutputBytes - finalLength - sidecarBytes }
      // Publish an independent graph and pre-admit both the structured serializer
      // and its result. Native reply owners may then retire prior to document cleanup.
      const serializer = accounting?.reserve({})
      let published = envelope
      try {
        measureJson(envelope, metaBudget, (bytes, nodes) => {
          const weight = 2 * bytes + 128 * nodes
          publication?.grow('published receipt and diagnostics', weight)
          serializer?.grow('receipt serialization scratch', weight)
        })
        if (accounting) published = structuredClone(envelope)
      } finally { serializer?.release() }
      signal.throwIfAborted()
      return { bytes, mimeType, format, ...published, files: linkedFiles }
    }
    let inFlight: Promise<unknown> | undefined
    let drained: Promise<void> | undefined
    const write: PreparedWriter['write'] = describe => {
      if (!available) return Promise.reject(failure('invalid_contract', 'pandoc.export', 'Prepared writer has expired'))
      available = false
      const started = exportPrepared(describe)
      inFlight = started
      // Observe rejection immediately, even if the borrower abandons its promise.
      drained = started.then(() => {}, () => {})
      return started
    }
    let value: T
    try {
      value = await use({ reference, get receiptOptions() { return receiptOptions() }, write })
    } catch (error) {
      available = false
      // A callback exception keeps precedence while all writer ownership drains.
      if (drained) await drained
      throw error
    }
    available = false
    if (inFlight) await inFlight
    signal.throwIfAborted()
    if (inFlight && publication && options.retainArtifact) { options.retainArtifact(publication); handedOff = true }
    return value
  } finally {
    returned?.release()
    verification?.release()
    writerInput?.release()
    if (!handedOff) publication?.release()
  }
}
