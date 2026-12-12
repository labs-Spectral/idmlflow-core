import { isContract, operationNames, type Limits, type AssemblyManifest, type ResourceManifest, type SuppliedResource, type WasmEngine } from './generated/contracts.js'
import type { ResourceHost } from './resource-host.js'
import type { RuntimeAccounting, RuntimeLease } from './runtime-accounting.js'
import { captureSupply, HostResources } from './worker/host-resources.js'
import { arity } from './worker/handles.js'
import { Lifecycle } from './worker/lifecycle.js'
import { failure, type Operation, type Progress, type SdkOutput, type WorkerRequest } from './worker/protocol.js'
import { fixedByteView } from './wasm/bytes.js'

export interface WorkerPort extends EventTarget {
  postMessage(message: WorkerRequest, transfer?: Transferable[]): void
  terminate(): void | Promise<void>
}
export interface ClientOptions {
  accounting?: RuntimeAccounting
  limits: Limits
  resourceHost?: ResourceHost
  maxHeapBytes?: number
  wasmAssetUrl?: URL
  workerFactory?: () => WorkerPort
}
export interface ResponseLease {
  /** Keep only the indicated subgraphs of this native result. */
  keep(...values: unknown[]): void
  release(): void
}
export interface RequestOptions {
  /** Accept ownership of the returned host graph when shared accounting is enabled. */
  retainResponse?: (lease: ResponseLease) => void
  moduleInputs?: import('./worker/extensions.js').ModuleInputs
  signal?: AbortSignal
  onProgress?: (progress: Progress) => void
}
export type ReadonlyResourceManifest = readonly Readonly<ResourceManifest[number]>[]
export interface OpenInput { bytes: Uint8Array, manifest: ReadonlyResourceManifest, limits?: Limits, documentPath?: AssemblyManifest['documentPath'], resourceHost?: ResourceHost }
type Value<R> = R extends { value: infer T } ? T : never
type AsyncResult<K extends Operation> = Promise<SdkOutput<Value<ReturnType<WasmEngine[K]>>>>
export type IdmlClient = {
  [K in Exclude<Operation, 'open'>]: (...args: [...Parameters<WasmEngine[K]>, options?: RequestOptions]) => AsyncResult<K>
} & {
  readonly limits?: Readonly<Limits>
  readonly maxHeapBytes?: number
  open(input: OpenInput, options?: RequestOptions): AsyncResult<'open'>
  dispose(): Promise<void>
}

// Capture once: the host index, Worker clone, validation and wire must all see the
// same values, including when a caller supplied getters.
function captureManifest(manifest: ReadonlyResourceManifest, count: number, lease: RuntimeLease): ResourceManifest {
  const rows: ResourceManifest = []
  for (let i = 0; i < count; i++) {
    const entry = manifest[i]
    if (!entry || typeof entry !== 'object') throw failure('invalid_contract', 'Invalid open manifest row')
    lease.grow('open manifest row and wire', 512)
    const row = Object.create(null)
    for (const key in entry) {
      if (!Object.hasOwn(entry, key)) continue
      if (key !== 'resourceId' && key !== 'relativePath' && key !== 'byteLength' && key !== 'sha256')
        throw failure('invalid_contract', 'Unknown open manifest field')
      const value = entry[key]
      if (typeof value === 'string') lease.grow('open manifest strings, clone and JSON', 16 * value.length)
      else if (typeof value === 'object' && value !== null) throw failure('invalid_contract', 'Invalid open manifest field')
      row[key] = value
    }
    rows.push(row)
  }
  return rows
}

export function createIdmlClient(options: ClientOptions): IdmlClient {
  const budget = Object.freeze({ ...options.limits })
  if (!isContract('Limits', budget)) throw failure('invalid_contract', 'Expected finite positive client limits')
  const factory = options.workerFactory ?? (() => new Worker(new URL('./worker/idml.worker.js', import.meta.url), { type: 'module' }))
  const accounting = options.accounting
  const maxHeapBytes = options.maxHeapBytes
  const lifecycle = new Lifecycle(factory, options.wasmAssetUrl?.href, maxHeapBytes, accounting)
  const methods = operationNames.map(operation => {
    async function invoke(...params: unknown[]) {
      const count = operation === 'open' ? 1 : arity(operation)
      const request = params[count] as RequestOptions | undefined
      return lifecycle.run(operation, { ...request }, lease => {
        if (params.length < count || params.length > count + 1) throw failure('invalid_contract', 'Unexpected argument count')
        if (operation === 'supplyResource' && lease)
          return { args: [params[0], captureSupply(params[1] as SuppliedResource, lease)] }
        if (operation !== 'open') return { args: params.slice(0, count) }
        const input = params[0] as OpenInput
        const source = fixedByteView(input.bytes)
        if (!source) throw failure('invalid_contract', 'Expected IDML bytes')
        const size = source.byteLength
        const { manifest, documentPath, resourceHost = options.resourceHost, limits: requested = budget } = input
        const limits = { ...requested }
        if (!isContract('Limits', limits) || !Array.isArray(manifest)) {
          throw failure('invalid_contract', 'Invalid open manifest or limits')
        }
        for (const name of Object.keys(budget) as (keyof Limits)[]) {
          if (limits[name] > budget[name]) throw failure('limit_exceeded', 'Open limits exceed the client budget')
        }
        if (size > limits.maxPackageBytes) throw failure('limit_exceeded', 'Package bytes exceed limit')
        if (resourceHost && typeof resourceHost.read !== 'function') throw failure('invalid_contract', 'Expected a resource host')
        const entries = manifest.length
        if (entries > limits.maxEntries) throw failure('limit_exceeded', 'Manifest entry count')
        if (documentPath !== undefined && typeof documentPath !== 'string') throw failure('invalid_contract', 'Invalid document path')
        lease?.grow('open manifest envelope', 512 + 16 * (documentPath?.length ?? 0))
        const captured = lease ? captureManifest(manifest, entries, lease) : manifest
        const resources = documentPath === undefined ? captured : { documentPath, entries: captured }
        if (!isContract('OpenResources', resources)) throw failure('invalid_contract', 'Invalid document resource scope')
        lease?.grow('transferred IDML open snapshot', size)
        const snapshot = new Uint8Array(size)
        snapshot.set(source)
        return { args: [snapshot, resources, limits], transfers: [snapshot.buffer],
          resources: resourceHost && new HostResources(resourceHost, captured, limits, accounting) }
      })
    }
    return [operation, invoke]
  })
  return { ...Object.fromEntries(methods), limits: budget, maxHeapBytes, dispose: () => lifecycle.dispose() } as IdmlClient
}
