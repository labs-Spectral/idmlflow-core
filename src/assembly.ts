import { isContract, type Limits, type ResourceManifest } from './generated/contracts.js'
import { normalizePath } from './assembly/path.js'
import { zipIndex, type SourceFile } from './assembly/zip-index.js'
import { LeasePool, type ResourceHost } from './resource-host.js'
import { failure } from './worker/protocol.js'
import type { OpenInput, ReadonlyResourceManifest } from './client.js'
import type { RuntimeAccounting, RuntimeLease } from './runtime-accounting.js'

export type AssemblyLimits = Limits & { maxAssemblyBytes?: number }
export interface AssemblyFile { relativePath: string, file: Blob }
export interface AssemblyMember { readonly resourceId: string, readonly relativePath: string, readonly sourcePath: string, readonly archivePath?: string }
export interface AssemblyDocument extends AssemblyMember {
  /** The complete selected namespace. Rust resolves links relative to this document. */
  readonly manifest: ReadonlyResourceManifest
  readonly resourceHost: ResourceHost
  /** With shared accounting, release this source copy after open settles or when abandoning the input. */
  openInput(signal?: AbortSignal): Promise<OpenInput & { resourceHost: ResourceHost, release(): void }>
}
export interface AssemblySource {
  readonly documents: readonly AssemblyDocument[]
  /** Selected resources. When several namespaces are present, ZIP members are prefixed by the archive path. */
  readonly manifest: ReadonlyResourceManifest
  readonly resourceHost: ResourceHost
  readonly resources: readonly AssemblyMember[]
  /** Bytes reserved by in-flight document reads and outstanding resource leases. */
  readonly ownedBytes: number
  whenReadsSettled(): Promise<void>
  dispose(): void
}

function over(message: string) { return failure('limit_exceeded', message, 'assembly') }

export async function collectAssembly(files: readonly AssemblyFile[], options: { limits: AssemblyLimits, signal?: AbortSignal, accounting?: RuntimeAccounting }): Promise<AssemblySource> {
  const { maxAssemblyBytes, ...limits } = options.limits ?? {}
  if (maxAssemblyBytes !== undefined && (!Number.isSafeInteger(maxAssemblyBytes) || maxAssemblyBytes <= 0))
    throw failure('invalid_contract', 'Invalid assembly ZIP byte limit', 'assembly')
  if (!isContract('Limits', limits)) throw failure('invalid_contract', 'Invalid assembly limits', 'assembly')
  const { signal, accounting } = options
  const index = accounting?.reserve({})
  try { return await collect(files, limits, maxAssemblyBytes ?? limits.maxPackageBytes, index, accounting, signal) }
  catch (error) { index?.release(); throw error }
}

async function collect(files: readonly AssemblyFile[], limits: Limits, maxAssemblyBytes: number,
    index?: RuntimeLease, accounting?: RuntimeAccounting, signal?: AbortSignal): Promise<AssemblySource> {
  signal?.throwIfAborted()
  if (files.length > limits.maxEntries) throw over('Assembly file count')
  const pool = new LeasePool(limits, accounting)
  const storage = new Map<string, SourceFile>()
  const documents: AssemblyDocument[] = []
  const resources: AssemblyMember[] = []
  const encoder = new TextEncoder()
  let metadataLeft = limits.maxArtifactBytes
  let expandedLeft = limits.maxExpandedBytes
  let entriesLeft = limits.maxEntries
  const members = new Map<string, Map<string, AssemblyMember | null>>()
  const loosePaths = new Map<string, boolean>()

  function charge(path: string, overhead: number) {
    if (path.length + overhead > metadataLeft) throw over('Assembly index metadata')
    // Retained normalized paths, maps, manifest rows and sorting prefixes. Charge before encoding.
    index?.grow('assembly path and index entries', 8 * path.length + 4 * overhead)
    metadataLeft -= encoder.encode(path).byteLength + overhead
    if (metadataLeft < 0) throw over('Assembly index metadata')
  }
  async function add(container: string, archivePath: string | undefined, sourcePath: string, file?: SourceFile) {
    if (entriesLeft-- <= 0) throw over('Assembly entry count')
    if (archivePath !== undefined) charge(sourcePath, 128)
    const path = normalizePath(sourcePath)
    if (file && /[\\/]$/u.test(sourcePath)) throw failure('invalid_path', 'Expected an assembly file', 'assembly')
    let scope = members.get(container)
    if (!scope) members.set(container, scope = new Map())
    if (scope.has(path)) throw failure('ambiguous_path', 'Duplicate normalized assembly path', 'assembly')
    if (!file) { scope.set(path, null); return }
    if (path.toLowerCase().endsWith('.zip')) throw failure('invalid_archive', 'Nested assembly ZIP', 'assembly')
    if (!Number.isSafeInteger(file.size) || file.size < 0 || file.size > expandedLeft) throw over('Assembly expanded bytes')
    expandedLeft -= file.size
    const idml = path.toLowerCase().endsWith('.idml')
    if (idml && file.size > limits.maxPackageBytes) throw over('IDML package bytes')
    // Hash the source identity, without reading the resource. JSON preserves component boundaries.
    if (container.length + path.length > metadataLeft) throw over('Assembly identity metadata')
    const identity = accounting?.reserve({ 'assembly identity, JSON and UTF-8 digest input': 1024 + 24 * (container.length + path.length) })
    let resourceId: string
    try {
      const digest = await crypto.subtle.digest('SHA-256', encoder.encode(JSON.stringify([container, path])))
      resourceId = Array.from(new Uint8Array(digest), n => n.toString(16).padStart(2, '0')).join('')
      charge(resourceId, resourceId.length)
    } finally { identity?.release() }
    scope.set(path, Object.freeze({ resourceId, relativePath: path, sourcePath, archivePath }))
    storage.set(resourceId, file)
  }
  for (const { relativePath, file: blob } of files) {
    signal?.throwIfAborted()
    if (relativePath.length > metadataLeft) throw over('Assembly index metadata')
    charge(relativePath, 128)
    const path = normalizePath(relativePath)
    if (loosePaths.has(path)) throw failure('ambiguous_path', 'Duplicate selected path', 'assembly')
    loosePaths.set(path, true)
    if (path.toLowerCase().endsWith('.zip')) {
      for await (const entry of zipIndex(blob, { maxPackageBytes: maxAssemblyBytes }, metadataLeft, size => {
        index?.grow('retained ZIP directory and comments', 8 * size)
        metadataLeft -= size
        if (metadataLeft < 0) throw over('Aggregate ZIP index metadata')
      }, signal, accounting)) {
        await add(path, relativePath, entry.sourcePath, entry.directory ? undefined : entry.file)
      }
    } else {
      await add('', undefined, relativePath, { sourcePath: relativePath, size: blob.size, async read(active) {
        active.throwIfAborted()
        return new Uint8Array(await blob.arrayBuffer())
      } })
    }
  }
  rejectFileParents(loosePaths)
  const assemblyManifest: ResourceManifest = []
  const allResources = new Map<string, ResourceManifest[number]>()
  function host(allowed: Map<string, ResourceManifest[number]>): ResourceHost {
    return { async read(request, active) {
      const entry = allowed.get(request.resourceId)
      return pool.read(request, active, entry, storage.get(request.resourceId))
    } }
  }
  for (const [container, scope] of members) {
    rejectFileParents(scope)
    const listed: AssemblyMember[] = []
    const manifest: ResourceManifest = []
    const allowed = new Map<string, ResourceManifest[number]>()
    for (const [path, member] of scope) {
      if (member === null) continue
      if (path.toLowerCase().endsWith('.idml')) { listed.push(member); continue }
      const entry = Object.freeze({ resourceId: member.resourceId, relativePath: path, byteLength: storage.get(member.resourceId)!.size })
      manifest.push(entry)
      allowed.set(entry.resourceId, entry)
      const prefixed = container && members.size > 1
      if (prefixed) index?.grow('namespace prefix construction', 2 * (container.length + path.length + 1))
      const prefix = prefixed ? container + '/' : ''
      if (prefix) charge(prefix + path, 32)
      assemblyManifest.push(prefix ? Object.freeze({ ...entry, relativePath: prefix + path }) : entry)
      allResources.set(entry.resourceId, entry)
      resources.push(member)
    }
    manifest.sort((a, b) => compare(a.relativePath, b.relativePath))
    Object.freeze(manifest)
    const resourceHost = host(allowed)
    for (const member of listed) {
      documents.push(Object.freeze({ ...member, manifest, resourceHost, async openInput(abort?: AbortSignal) {
        const active = abort ? AbortSignal.any([abort, pool.lifetime.signal]) : pool.lifetime.signal
        active.throwIfAborted()
        const original = storage.get(member.resourceId)!
        const input = await pool.readPackage(original, active)
        return Object.assign(input, { manifest, documentPath: member.relativePath, limits: { ...limits }, resourceHost })
      } }))
    }
  }
  signal?.throwIfAborted()
  if (!documents.length) throw failure('missing_document', 'Assembly contains no IDML document', 'assembly')
  documents.sort((a, b) => compare(a.archivePath ?? '', b.archivePath ?? '') || compare(a.relativePath, b.relativePath))
  resources.sort((a, b) => compare(a.archivePath ?? '', b.archivePath ?? '') || compare(a.relativePath, b.relativePath))
  assemblyManifest.sort((a, b) => compare(a.relativePath, b.relativePath))
  Object.freeze(assemblyManifest)
  return {
    documents: Object.freeze(documents), resources: Object.freeze(resources),
    manifest: assemblyManifest, resourceHost: host(allResources),
    get ownedBytes() { return pool.ownedBytes },
    whenReadsSettled: () => pool.whenReadsSettled(),
    dispose() { storage.clear(); pool.dispose(() => index?.release()) },
  }
}

function compare(a: string, b: string) { return a < b ? -1 : a > b ? 1 : 0 }

// Sorting with the trailing separator makes every file immediately precede its first descendant.
// This avoids re-hashing each ancestor prefix of a long source path.
function rejectFileParents(paths: ReadonlyMap<string, unknown>) {
  const sorted = Array.from(paths, ([path, file]) => ({ prefix: path + '/', file }))
    .sort((a, b) => compare(a.prefix, b.prefix))
  for (let i = 1; i < sorted.length; i++) {
    const parent = sorted[i - 1]
    if (parent.file && sorted[i].prefix.startsWith(parent.prefix)) {
      throw failure('ambiguous_path', 'An assembly file is also a directory', 'assembly')
    }
  }
}
