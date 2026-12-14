import {
  collectAssembly,
  type AssemblyDocument,
  type AssemblyFile,
  type AssemblySource,
  type AssemblyLimits,
} from '../assembly.js'
import { normalizePath } from '../assembly/path.js'
import { isContract, type ResourceManifest } from '../generated/contracts.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { captureMarkdownMediaDirectory } from '../projection.js'
import { captureWordStyleNames } from '../docx/style-names.js'
import { graphBudget, invalid, limit } from './budget.js'
import type {
  CompositionLimits,
  CompositionOccurrence,
  CompositionRequest,
  CompositionSelector,
  CompositionSource,
} from './types.js'
import type { PandocAstBudget } from '../pandoc/types.js'

type Capture = ReturnType<typeof graphBudget>
export function canonicalManifest(entries: ResourceManifest) {
  // Work on an owned array. Native resource lookup uses IDs and paths, not row order.
  return entries.sort((a, b) => (a.resourceId < b.resourceId ? -1 : a.resourceId > b.resourceId ? 1 : 0))
}
export function captureDocument(
  doc: AssemblyDocument,
  capture: Capture,
  selection: 'collected-files' | 'supplied-document'
) {
  const { resourceId, relativePath, sourcePath, archivePath, manifest, openInput, resourceHost } = doc
  const member = capture.capture({ selection, resourceId, relativePath, sourcePath, archivePath: archivePath ?? null })
  const read = resourceHost?.read
  if (
    typeof resourceId !== 'string' ||
    !resourceId ||
    normalizePath(relativePath) !== relativePath ||
    normalizePath(sourcePath) !== relativePath ||
    typeof openInput !== 'function' ||
    typeof read !== 'function'
  )
    throw invalid('Invalid selected assembly document')
  if (archivePath !== undefined) normalizePath(archivePath)
  const entries = capture.capture(manifest)
  if (!isContract('ResourceManifest', entries)) throw invalid('Invalid document manifest')
  return {
    member,
    entries: canonicalManifest(entries),
    openInput: openInput.bind(doc),
    host: resourceHost,
    read: read.bind(resourceHost),
  }
}
function captureSelector(input: CompositionSelector | undefined, capture: Capture) {
  if (input === undefined) return
  const selector = capture.capture(input)
  const fields = Object.keys(selector)
  if ('resourceId' in selector && fields.length === 1 && typeof selector.resourceId === 'string' && selector.resourceId)
    return selector
  if (
    'relativePath' in selector &&
    fields.every((k) => k === 'relativePath' || k === 'archivePath') &&
    normalizePath(selector.relativePath) === selector.relativePath &&
    (selector.archivePath === undefined || normalizePath(selector.archivePath) === selector.archivePath)
  )
    return selector
  throw invalid('Expected an exact document selector')
}
function captureSource(
  source: CompositionSource,
  capture: Capture,
  limits: AssemblyLimits | undefined,
  selection: { remaining: number },
  owner?: RuntimeLease
) {
  if (!source || typeof source !== 'object') throw invalid('Expected a composition source')
  if (!('files' in source)) {
    const owned = captureDocument(source, capture, 'supplied-document')
    return async () => owned
  }
  if (!limits) throw invalid('File selection requires assembly limits')
  const { files, document } = source
  const selector = captureSelector(document, capture)
  const count = files.length
  if (!Array.isArray(files) || !Number.isSafeInteger(count) || count > limits.maxEntries)
    throw limit('Too many assembly files')
  const selected: AssemblyFile[] = []
  let expandedLoose = 0
  for (let i = 0; i < count; i++) {
    const { relativePath, file } = files[i]
    const path = capture.capture(relativePath)
    if (typeof path !== 'string') throw invalid('Expected a file path')
    const blob: Blob = Blob.prototype.slice.call(file)
    if (blob.size > selection.remaining) throw limit('Aggregate selected file bytes exceed the composition budget')
    selection.remaining -= blob.size
    if (path.toLowerCase().endsWith('.zip')) {
      if (blob.size > (limits.maxAssemblyBytes ?? limits.maxPackageBytes))
        throw limit('Assembly ZIP exceeds input limits')
    } else {
      if (blob.size > limits.maxExpandedBytes - expandedLoose)
        throw limit('Selected file bytes exceed the assembly budget')
      expandedLoose += blob.size
    }
    owner?.grow('composition Blob and descriptor', 128 + blob.size)
    selected.push({ relativePath: path, file: blob })
  }
  return async (sources: AssemblySource[], signal: AbortSignal, accounting?: RuntimeAccounting) => {
    const assembly = await collectAssembly(selected, { limits, signal, accounting })
    sources.push(assembly)
    const matches =
      selector === undefined
        ? assembly.documents
        : assembly.documents.filter((d) =>
            'resourceId' in selector
              ? d.resourceId === selector.resourceId
              : d.relativePath === selector.relativePath &&
                (d.archivePath === undefined ? undefined : normalizePath(d.archivePath)) === selector.archivePath
          )
    if (matches.length !== 1) throw invalid('Select exactly one document by its namespace and path or resource ID')
    return captureDocument(matches[0], capture, 'collected-files')
  }
}

export function captureRequest(
  request: CompositionRequest,
  budget: PandocAstBudget,
  limits: CompositionLimits,
  assembly: AssemblyLimits | undefined,
  owner: RuntimeLease | undefined,
  locate: (id: string | null) => void
) {
  const capture = graphBudget(budget, owner)
  const { occurrences, order: requestedOrder, referencePolicy, target, metadata: requestedMetadata } = request
  for (const key in target)
    if (
      Object.hasOwn(target, key) &&
      !['format', 'referenceDoc', 'wordStyleNames', 'markdownMediaDirectory', 'imageConversion'].includes(key)
    )
      throw invalid('Unsupported composition target option')
  const { format, referenceDoc, wordStyleNames, markdownMediaDirectory, imageConversion } = target
  if (!['docx', 'odt', 'markdown'].includes(format))
    throw invalid('Select the DOCX, ODT or Markdown composition writer')
  if (!['strict', 'keep-text'].includes(referencePolicy)) throw invalid('Select a composition reference policy')
  if (imageConversion !== undefined && !isContract('ImageConversionPolicy', imageConversion))
    throw invalid('Unknown image conversion policy')
  if (!Array.isArray(occurrences) || !occurrences.length) throw invalid('Expected ordered composition occurrences')
  const count = occurrences.length
  if (count > limits.maxOccurrences || count > budget.maxNodes) throw limit('Too many composition occurrences')
  const order = capture.capture(requestedOrder)
  if (!order || typeof order.source !== 'string' || !order.source.trim() || typeof order.modifiedByUser !== 'boolean')
    throw invalid('Invalid order attribution')
  const metadata = capture.capture(requestedMetadata ?? {})
  if (
    typeof metadata !== 'object' ||
    metadata === null ||
    Array.isArray(metadata) ||
    Object.entries(metadata).some(([k, v]) => !['title', 'lang'].includes(k) || typeof v !== 'string')
  )
    throw invalid('Expected common title or lang strings')
  const styles = captureWordStyleNames(wordStyleNames, format, budget, owner)
  const directory = captureMarkdownMediaDirectory(markdownMediaDirectory)
  const ids = new Set<string>()
  const selection = { remaining: limits.maxSelectionBytes }
  const chapters = []
  for (let i = 0; i < count; i++) {
    const { id, source, mapping, scope = 'shared', provenance } = occurrences[i] as CompositionOccurrence
    if (typeof id !== 'string') throw invalid('Expected a string occurrence ID')
    capture.capture(id)
    if (!id.trim() || ids.has(id)) throw invalid('Expected a unique nonempty occurrence ID')
    ids.add(id)
    locate(id)
    if (scope !== 'shared' && scope !== 'chapter') throw invalid('Expected shared or chapter resource scope')
    const profile = capture.capture(mapping)
    if (!isContract('MappingProfile', profile)) throw invalid('Invalid chapter mapping profile')
    const callerProvenance = capture.capture(provenance ?? null)
    if (
      callerProvenance !== null &&
      (typeof callerProvenance !== 'object' ||
        Array.isArray(callerProvenance) ||
        Object.values(callerProvenance).some((v) => typeof v !== 'string'))
    )
      throw invalid('Expected caller provenance strings')
    chapters.push({
      id,
      scope,
      profile,
      callerProvenance,
      select: captureSource(source, capture, assembly, selection, owner),
    })
    locate(null)
  }
  return { chapters, order, referencePolicy, format, referenceDoc, styles, directory, imageConversion, metadata }
}
export type CapturedRequest = ReturnType<typeof captureRequest>
