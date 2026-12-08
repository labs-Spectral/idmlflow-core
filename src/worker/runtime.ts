import { isContract, operationNames, type DocumentId, type EngineResult, type Handle, type Limits, type ResourceNeed, type StageRef, type WasmEngine } from '../generated/contracts.js'
import { NativeResponses, fitsControl, responseLimit } from '../wasm/response.js'
import { loadIdmlWasm } from '../wasm/loader.js'
import { acquireWasm } from './asset.js'
import { PhaseModules, type TrustedModule } from './extensions.js'
import { envelope, failure, sameJob, type ResourceReply, type Run, type WorkerRequest, type WorkerResponse } from './protocol.js'

import { ResourceRelay } from './resources.js'

export type { TrustedModule, ExtensionReceipt, ModuleConfig } from './extensions.js'
export interface WorkerScope {
  addEventListener(type: 'message', listener: (event: MessageEvent<WorkerRequest>) => void): void
  postMessage(message: WorkerResponse): void
}
export interface WorkerOptions {
  wasmBytes?: () => Uint8Array | Promise<Uint8Array>
  modules?: readonly TrustedModule[]
}
/** Install once at the top level of a dedicated integrator-owned module Worker. */
export function installIdmlWorker(scope: WorkerScope, options: WorkerOptions = {}) {
  const registry = new PhaseModules(options.modules ?? [])
  let engine: WasmEngine | undefined
  let active: Run | undefined
  let meter: NativeResponses | undefined
  let checkpoint = 0
  let resume: (() => void) | undefined
  let supply: ((reply: ResourceReply) => void) | undefined
  const documents = new Map<number, { id: DocumentId, limits: Limits }>()
  function value<T>(result: EngineResult<T>) {
    if ('error' in result) throw result.error
    return result.value
  }

  async function execute(req: Run) {
    const id = envelope(req)
    let initializing = !engine
    // Report a checkpoint only after its variable payload has been admitted.
    const reported = (live?: number) => meter ? { responseUse: meter.report(live) } : {}
    const progress = (phase: string) => new Promise<void>(resolve => {
      const cloned = meter?.clone(phase) ?? 0
      resume = resolve
      scope.postMessage({ ...id, kind: 'progress', ...reported(meter && meter.live + cloned), checkpoint: ++checkpoint, progress: { phase } })
    })
    try {
      if (!engine) {
        await progress('initialize')
        const bytes = options.wasmBytes ? await options.wasmBytes() : await acquireWasm(req.wasmAssetUrl)
        engine = await loadIdmlWasm(bytes, req.maxHeapBytes, () => meter)
        initializing = false
      }
      const first = req.args[0] as Handle | StageRef | undefined
      const handle = first && typeof first === 'object' && 'id' in first ? first.id : first
      const doc = handle && documents.get(handle.session)
      const read = (need: ResourceNeed) => new Promise<Uint8Array>((resolve, reject) => {
        supply = reply => {
          if ('error' in reply) reject(reply.error)
          else if (!(reply.bytes instanceof Uint8Array) || reply.bytes.length > need.maxBytes) {
            reject(failure('invalid_resource', 'Invalid transferred resource', 'resources'))
          } else resolve(reply.bytes)
        }
        const clone = meter?.clone(need) ?? 0
        scope.postMessage({ ...id, ...reported(meter && meter.live + clone), kind: 'resourceRead', checkpoint: ++checkpoint, document: doc!.id, need })
      })
      const relay = doc ? new ResourceRelay(doc.id, doc.limits.maxEntries, {
        checkpoint: meter && (() => meter!.checkpoint()),
        preflight: (stage, spec) => value(engine!.resourceRequirements(stage, spec)),
        read,
        supply: (document, need, bytes) => {
          const release = meter?.checkpoint()
          const array = new Array<number>(bytes.length)
          for (let i = 0; i < bytes.length; i++) array[i] = bytes[i]
          value(engine!.supplyResource(document, {
            resourceId: need.resourceId, generation: document.session, byteLength: bytes.length, bytes: array,
          }))
          release?.()
        },
        consumed: () => {
          if (!meter) { scope.postMessage({ ...id, kind: 'resourceConsumed', checkpoint }); return }
          return new Promise<void>(resolve => {
            resume = resolve
            scope.postMessage({ ...id, ...reported(), kind: 'resourceConsumed', checkpoint })
          })
        },
        evict: ids => {
          const release = meter?.checkpoint()
          value(engine!.evictResources(doc.id, ids))
          release?.()
        },
      }) : undefined
      const output = await registry.execute(engine, req.operation, req.args, progress, req.moduleInputs, relay, meter)
      if (req.operation === 'open' && req.resourceHost) {
        const document = output.value as DocumentId
        documents.set(document.session, { id: document, limits: req.args[2] as Limits })
      }
      if (req.operation === 'release' && doc) documents.delete(doc.id.session)
      const hostBytes = meter?.clone(output)
      scope.postMessage({ ...id, ...reported(hostBytes), kind: 'result', output })
    } catch (cause) {
      const reason = initializing && !meter && cause instanceof Error ? Object.getOwnPropertyDescriptor(cause, 'message')?.value : undefined
      let error = isContract('EngineError', cause) ? cause
        : failure(initializing ? 'worker_init' : 'worker_failed', typeof reason === 'string' ? reason.slice(0, 256) : 'Worker operation failed')
      let hostBytes = 0
      try { if (meter && !fitsControl(error)) hostBytes = meter.clone(error) }
      catch { error = responseLimit() } // Fixed control covered by the job, even with zero slice.
      if (meter?.failed) error = responseLimit()
      scope.postMessage({ ...id, ...reported(hostBytes), kind: 'error', error, fatal: !!meter?.failed || initializing || !isContract('EngineError', cause) ||
          (req.maxHeapBytes !== undefined && 'phase' in error && error.phase === 'bindings' && error.code === 'limit_exceeded') })
    } finally {
      resume = undefined
      supply = undefined
      active = undefined
      meter = undefined
    }
  }
  scope.addEventListener('message', ({ data }) => {
    if (!data) return
    if (data.protocolVersion !== 1) {
      scope.postMessage({ ...envelope(data), kind: 'error', error: failure('incompatible_version', 'Unknown Worker protocol version') })
      return
    }
    if (data.kind === 'resourceReply') {
      if (active && sameJob(data, active) && data.checkpoint === checkpoint) {
        const accept = supply
        supply = undefined
        if (accept) { meter?.grant(data.responseBytes!); accept(data.supply) }
      }
      return
    }
    if (data.kind === 'continue') {
      if (active && sameJob(data, active) && data.checkpoint === checkpoint) {
        const next = resume
        resume = undefined
        if (next) { meter?.grant(data.responseBytes!); next() }
      }
      return
    }
    if (data.kind !== 'run') return
    if (active || !operationNames.includes(data.operation) || !Array.isArray(data.args)) {
      const error = active ? failure('busy', 'Worker is executing a job') : failure('invalid_contract', 'Invalid Worker operation')
      scope.postMessage({ ...envelope(data), kind: 'error', error })
      return
    }
    active = data
    if (data.responseBytes !== undefined) { meter = new NativeResponses(); meter.grant(data.responseBytes) }
    checkpoint = 0
    void execute(data)
  })
}
