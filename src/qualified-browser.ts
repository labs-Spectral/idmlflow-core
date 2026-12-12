import { checkComposition, composeDocument, type ComposeOptions, type CompositionRequest, type CompositionLimits } from './composition/index.js'
import { compositionLimits as effectiveCompositionLimits } from './composition/budget.js'
import { createBrowserImageConversionPort, type ImageConversionConfig, type ImageConversionLimits } from './images/index.js'
import { collectAssembly, type AssemblyFile, type AssemblyLimits, type AssemblySource } from './assembly.js'
import { createIdmlClient, type ResponseLease } from './client.js'
import type { Limits, MappingProfile, ProjectionTarget, ReferencePolicy } from './generated/contracts.js'
import { effectiveBudget, snapshotJson } from './pandoc/budget.js'
import { captureWordStyleNames } from './docx/style-names.js'
import { failure } from './pandoc/error.js'
import { createPandocAstPort, type BrowserPandocAstConfig } from './pandoc/port.js'
import pandoc from './pandoc/asset-manifest.json' with { type: 'json' }
import { captureMarkdownMediaDirectory, projectWithCapturedStyles, type ProjectedArtifact, type ProjectionOptions } from './projection.js'
import { createRuntimeBudget } from './runtime-accounting.js'
import { validateRuntimeProfile, type BrowserHostPolicy, type BrowserRuntimeProfile } from './runtime-profile.js'
import { fixedByteView } from './wasm/bytes.js'
import idml from './wasm/asset-manifest.json' with { type: 'json' }

export type BrowserRuntimeConfig = Pick<BrowserPandocAstConfig, 'budget' | 'loadPandocWasm'> & {
  loadImageMagickWasm?: ImageConversionConfig['loadWasm']
  imageConversionLimits?: Partial<ImageConversionLimits>
  hostPolicy: BrowserHostPolicy
  limits: Limits
  assemblyLimits?: Pick<AssemblyLimits, 'maxAssemblyBytes'>
  compositionLimits?: Partial<CompositionLimits>
  occurrenceBudget?: BrowserPandocAstConfig['budget']
  wasmAssetUrl: URL
  maxSharedBytes?: number
}

type QualifiedBrowserRuntimeConfig = Omit<BrowserRuntimeConfig, 'hostPolicy'> & BrowserPandocAstConfig & {
  profile: BrowserRuntimeProfile
}

/** Legacy entry point that checks the versioned reference profile. */
export function createQualifiedBrowserRuntime(config: QualifiedBrowserRuntimeConfig) {
  const profile = { ...config.profile }
  validateRuntimeProfile(profile)
  const { limits, assemblyLimits, budget, wasmAssetUrl, maxSharedBytes, loadPandocWasm, loadImageMagickWasm, imageConversionLimits } = config
  return createBrowserRuntime({ hostPolicy: profile, limits, assemblyLimits, budget, wasmAssetUrl, maxSharedBytes,
    compositionLimits: config.compositionLimits, occurrenceBudget: config.occurrenceBudget,
    loadPandocWasm, loadImageMagickWasm, imageConversionLimits })
}

/** Serialized IDML and Pandoc session with an optional lazy image Worker. */
export function createBrowserRuntime(config: BrowserRuntimeConfig) {
  const {
    hostPolicy,
    limits: requestedLimits,
    budget: requestedBudget,
    wasmAssetUrl,
    loadPandocWasm,
    loadImageMagickWasm, imageConversionLimits,
    maxSharedBytes,
  } = config
  const idmlHeapBytes = hostPolicy?.idmlHeapBytes
  const pandocHeapBytes = hostPolicy?.pandocHeapBytes
  const hostSharedBytes = hostPolicy?.maxSharedBytes
  const requestedSharedBytes = maxSharedBytes === undefined ? hostSharedBytes : maxSharedBytes
  for (const bytes of [idmlHeapBytes, pandocHeapBytes, hostSharedBytes, requestedSharedBytes]) {
    if (!Number.isSafeInteger(bytes) || bytes <= 0)
      throw failure('invalid_contract', 'pandoc.validate', 'Expected positive safe integer host byte limits')
  }
  const limits = Object.freeze({ ...requestedLimits })
  const maxAssemblyBytes = config.assemblyLimits?.maxAssemblyBytes
  if (maxAssemblyBytes !== undefined && (!Number.isSafeInteger(maxAssemblyBytes) || maxAssemblyBytes <= 0))
    throw failure('invalid_contract', 'pandoc.validate', 'Invalid assembly ZIP byte limit')
  const budget = effectiveBudget(requestedBudget)
  const compositionLimits = effectiveCompositionLimits(config.compositionLimits, budget)
  const occurrenceBudget = effectiveBudget(config.occurrenceBudget ?? budget, budget)
  const capacity = createRuntimeBudget(Math.min(hostSharedBytes, requestedSharedBytes))
  // Both adapters validate their configuration now and create Workers on first use.
  const client = createIdmlClient({ limits, wasmAssetUrl, maxHeapBytes: idmlHeapBytes, accounting: capacity })
  const port = createPandocAstPort({ budget, loadPandocWasm, maxHeapBytes: pandocHeapBytes })
  if (!loadImageMagickWasm && imageConversionLimits)
    throw failure('invalid_contract', 'pandoc.resources', 'Image conversion limits require a runtime image loader')
  const images = loadImageMagickWasm && createBrowserImageConversionPort({
    loadWasm: loadImageMagickWasm, limits: imageConversionLimits,
  })
  const workers = capacity.reserve({
    'IDML linear memory': idmlHeapBytes,
    'Pandoc linear memory': pandocHeapBytes,
    'IDML asset and verification snapshot': 2 * idml.files['idmlflow_bg.wasm'].bytes,
    'Pandoc supplier, transferred snapshot and verification snapshot': 3 * pandoc.wasm.bytes,
  })
  const lifetime = new AbortController()
  let active: Promise<unknown> | undefined
  let closing: Promise<void> | undefined
  function startOperation() {
    if (lifetime.signal.aborted) throw failure('port_disposed', 'pandoc.worker', 'Runtime disposed')
    if (active) throw failure('invalid_contract', 'pandoc.worker', 'Runtime has an active conversion')
    let resolve!: () => void
    active = new Promise<void>(done => { resolve = done })
    return () => { active = undefined; resolve() }
  }
  async function composed<T>(operation: (engine: typeof client, request: CompositionRequest,
    writer: typeof port, options: ComposeOptions) => Promise<T>, request: CompositionRequest,
    options: Pick<ComposeOptions, 'signal' | 'expectedBinding'>) {
    const retire = startOperation()
    try {
      const { signal: caller, expectedBinding } = options
      const signal = caller ? AbortSignal.any([caller, lifetime.signal]) : lifetime.signal
      return await operation(client, request, port, { signal, expectedBinding, budget, accounting: capacity, occurrenceBudget,
        compositionLimits, imageConversion: images, assemblyLimits: { ...limits, ...(maxAssemblyBytes !== undefined && { maxAssemblyBytes }) } })
    } finally { retire() }
  }
  return {
    get ownedBytes() {
      return capacity.ownedBytes
    },
    get peakBytes() {
      return capacity.peakBytes
    },
    compose(request: CompositionRequest, options: Pick<ComposeOptions, 'signal' | 'expectedBinding'> = {}) {
      return composed(composeDocument, request, options)
    },
    checkComposition(request: CompositionRequest, options: Pick<ComposeOptions, 'signal'> = {}) {
      return composed(checkComposition, request, options)
    },
    async convert(
      files: readonly AssemblyFile[],
      mapping: MappingProfile,
      target: ProjectionTarget,
      options: Omit<ProjectionOptions, 'budget' | 'accounting' | 'retainArtifact'> & { referencePolicy?: ReferencePolicy } = {},
    ) {
      const retired = startOperation()
      const handles: ResponseLease[] = []
      const retainedHandle = { retainResponse: (lease: ResponseLease) => { handles.push(lease) } }
      let published: import('./runtime-accounting.js').RuntimeLease | undefined
      let source: AssemblySource | undefined
      const reservation = capacity.reserve({})
      let operationSignal: AbortSignal
      let artifact: ProjectedArtifact
      try {
        const referencePolicy = options.referencePolicy
        if (referencePolicy !== undefined && referencePolicy !== 'keep-text' && referencePolicy !== 'strict')
          throw failure('invalid_contract', 'pandoc.validate', 'Invalid hyperlink policy')
        const markdownMediaDirectory = captureMarkdownMediaDirectory(options.markdownMediaDirectory)
        const supplied = options.imageConversion
        if (images && supplied)
          throw failure('invalid_contract', 'pandoc.resources', 'Select a runtime image loader or a caller-owned image port')
        const imageConversion = images ?? supplied
        const callerSignal = options.signal
        const signal = callerSignal ? AbortSignal.any([lifetime.signal, callerSignal]) : lifetime.signal
        operationSignal = signal
        signal.throwIfAborted()
        const length = files.length
        if (!Number.isSafeInteger(length) || length < 0 || length > limits.maxEntries)
          throw failure('limit_exceeded', 'pandoc.resources', 'Too many source files')
        // Logical allowances for the retained input, structured clone and UTF-8
        // wire representation, plus graph nodes in the host and Worker.
        const chargeRequest = (bytes: number, nodes: number) =>
          reservation.grow('captured request and wire copies', 8 * bytes + 128 * nodes)
        const capturedMapping = snapshotJson(mapping, budget, chargeRequest).snapshot as MappingProfile
        const capturedTarget = snapshotJson(target, budget, chargeRequest).snapshot as ProjectionTarget
        const wordStyleNames = captureWordStyleNames(options.wordStyleNames, capturedTarget.format, budget, reservation)
        const selected: AssemblyFile[] = []
        for (let i = 0; i < length; i++) {
          const { relativePath, file } = files[i]
          if (typeof relativePath !== 'string')
            throw failure('invalid_contract', 'pandoc.resources', 'Expected a source path')
          snapshotJson(relativePath, budget, chargeRequest)
          reservation.grow('source descriptor and Blob', 128 + file.size)
          selected.push({ relativePath, file })
        }
        const reference = options.referenceDoc
        let referenceDoc: ProjectionOptions['referenceDoc']
        if (reference) {
          const bytes = fixedByteView(reference.bytes)
          const { filename, sha256 } = reference
          snapshotJson(filename, budget, chargeRequest)
          if (sha256 !== undefined) snapshotJson(sha256, budget, chargeRequest)
          const byteLength = bytes?.byteLength
          if (!bytes || byteLength === undefined)
            throw failure('invalid_contract', 'pandoc.resources', 'Expected reference bytes')
          if (byteLength > budget.maxInputBytes)
            throw failure('limit_exceeded', 'pandoc.resources', 'Reference exceeds input budget')
          reservation.grow('captured reference', byteLength)
          referenceDoc = { filename, bytes: new Uint8Array(bytes), sha256 }
        }
        source = await collectAssembly(selected, { limits: { ...limits, maxAssemblyBytes }, signal, accounting: capacity })
        if (source.documents.length !== 1)
          throw failure('invalid_contract', 'pandoc.resources', 'Select one document per conversion')
        const book = source.documents[0]
        const input = await book.openInput(signal)
        const doc = (await client.open(input, { signal, ...retainedHandle }).finally(input.release)).value
        handles.at(-1)!.keep(doc)
        let converted = false
        try {
          const editorial = (await client.buildEditorial(doc, {}, { signal, ...retainedHandle })).value
          handles.at(-1)!.keep(editorial)
          const mapped = (referencePolicy === undefined
            ? await client.applyMapping(editorial, capturedMapping, { signal, ...retainedHandle })
            : await client.applyMappingWith(editorial, { profile: capturedMapping, references: referencePolicy }, { signal, ...retainedHandle })).value
          handles.at(-1)!.keep(mapped)
          artifact = await projectWithCapturedStyles(client, mapped, capturedTarget, port, book.resourceHost, {
            referenceDoc, accounting: capacity, retainArtifact: lease => { published = lease },
            budget, markdownMediaDirectory,
            signal,
          }, wordStyleNames, imageConversion)
          converted = true
        } finally {
          try { await client.release(doc) }
          catch (error) {
            const code = (error as { code?: string }).code ?? ''
            if ((converted && !signal.aborted) || !['stale_handle', 'disposed', 'foreign_handle', 'invalid_handle'].includes(code))
              throw error
          }
        }
      } finally {
        for (const handle of handles) handle.release()
        source?.dispose()
        if (source) await source.whenReadsSettled()
        reservation.release()
        published?.release()
        retired()
      }
      // Release can yield after conversion. Cancellation still owns publication.
      operationSignal.throwIfAborted()
      return artifact
    },
    dispose() {
      if (!closing) {
        lifetime.abort()
        closing = (async () => {
          await Promise.allSettled(active ? [active] : [])
          await Promise.all([client.dispose(), port.dispose(), images?.dispose()])
          workers.release()
        })()
      }
      return closing
    },
  }
}
