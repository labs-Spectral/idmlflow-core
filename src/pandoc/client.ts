import { fixedByteView } from '../wasm/bytes.js'
import type { RuntimeAllowance, RuntimeLease } from '../runtime-accounting.js'
import { controlBytes } from '../wasm/response.js'
import manifest from './asset-manifest.json' with { type: 'json' }
import { cancelled, classified, failure, PandocError } from './error.js'
import { effectiveBudget } from './budget.js'
import type { PandocAstPort, WriterOwnership } from './port.js'
import type { PandocRequest, PandocReply } from './protocol.js'
import { prepareExport, prepareMath, type PandocJob } from './request.js'
import { writerResultBytes } from './types.js'
import type { BrowserPandocAstConfig, MathMlConversionResult, PandocAstResult } from './types.js'

type Pending = { id: number; job: PandocJob; signal?: AbortSignal; part?: string; controller: AbortController; cleanup(): void
  ownership?: WriterOwnership; input?: RuntimeLease; slice?: RuntimeAllowance; loading?: Promise<unknown>; retiring?: boolean
  resolve(value: PandocAstResult | MathMlConversionResult): void; reject(reason: unknown): void }

export function createPandocAstPort(config: BrowserPandocAstConfig): PandocAstPort {
  if (typeof config?.loadPandocWasm !== 'function') throw failure('invalid_contract', 'pandoc.load', 'Expected a Pandoc asset loader')
  const maxHeapBytes = config.maxHeapBytes
  const host = effectiveBudget(config.budget)
  const queue = new Set<Pending>()
  const preparations = new Set<Promise<void>>()
  let worker: Worker | undefined
  let active: Pending | undefined
  let nextId = 0
  let disposed = false
  let joining: Promise<void> | undefined
  let closing: Promise<void> | undefined

  function finish(op: Pending, reply?: PandocReply, error?: unknown) {
    op.cleanup()
    op.input?.release()
    op.slice?.release()
    if (op.signal?.aborted || op.controller.signal.aborted) op.reject(cancelled(op.part))
    else if (reply?.ok) op.resolve(reply.result)
    else op.reject(reply ? new PandocError({ ...reply.error, part: reply.error.part ?? op.part ?? null }) : error)
    if (active === op) active = undefined
    queue.delete(op)
    pump()
  }
  function retire(op: Pending | undefined, error: unknown) {
    if (joining || op?.retiring) return
    if (op) op.retiring = true
    const owned = worker
    worker = undefined
    async function join() {
      try {
        const termination = owned?.terminate()
        if (op?.ownership && op.loading) await Promise.all([termination, op.loading.catch(() => {})])
        else await termination
      } catch {
        disposed = true
        const failureReason = failure('worker_failed', 'pandoc.worker', 'Pandoc Worker termination failed')
        // The unconfirmed generation still owns the offer and its transferred input.
        if (op) {
          op.cleanup()
          queue.delete(op)
          op.reject(failureReason)
        }
        for (const pending of queue) finish(pending, undefined, failureReason)
        throw failureReason
      }
      joining = undefined
      if (op) finish(op, undefined, error)
      else pump()
    }
    joining = join()
    void joining.catch(() => {})
  }
  function abort(op: Pending) {
    op.controller.abort()
    if (active === op) retire(op, cancelled(op.part))
    else finish(op, undefined, cancelled(op.part))
  }
  function pump() {
    if (active || joining || disposed) return
    const op = queue.values().next().value
    if (!op) return
    if (op.signal?.aborted) { abort(op); return }
    active = op
    void send(op)
  }
  async function send(op: Pending) {
    try {
      let wasm: Uint8Array<ArrayBuffer> | undefined
      if (!worker) {
        let bytes: Uint8Array
        try {
          const load = () => config.loadPandocWasm(op.controller.signal)
          const loading = op.ownership ? Promise.resolve().then(load) : load()
          op.loading = loading
          bytes = await loading
        }
        catch (error) { throw classified(error, 'resource_missing', 'pandoc.load', 'pandoc.wasm') }
        finally { op.loading = undefined }
        if (active !== op || op.retiring) return
        const view = fixedByteView(bytes)
        if (view?.byteLength !== manifest.wasm.bytes) throw failure('asset_integrity', 'pandoc.load', 'Pandoc WASM size differs from manifest', 'pandoc.wasm')
        wasm = new Uint8Array(view)
        const owned = new Worker(new URL('./pandoc.worker.js', import.meta.url), { type: 'module' })
        worker = owned
        owned.onmessage = ({ data }: MessageEvent<PandocReply>) => {
          const current = active
          if (worker !== owned || !current || current.id !== data.id || current.retiring) return
          let returned: RuntimeLease | undefined
          try {
            if (current.slice) {
              const use = data.allocationUse
              if (!use) throw failure('worker_failed', 'pandoc.worker', 'Missing writer allocation report')
              const live = data.ok ? writerResultBytes(data.result) : 0
              if (use.live !== live) throw failure('worker_failed', 'pandoc.worker', 'Invalid writer retained bytes')
              returned = current.slice.finish(use.peak, live)
              current.slice = undefined
            }
            if (!data.ok) {
              returned?.release()
              retire(current, new PandocError({ ...data.error, part: data.error.part ?? current.part ?? null }))
            } else {
              if (returned) current.ownership!.retain(returned)
              if (current.controller.signal.aborted) returned?.release()
              else finish(current, data)
            }
          } catch (error) { returned?.release(); retire(current, error) }
        }
        owned.onerror = owned.onmessageerror = () => {
          if (worker === owned) retire(active, failure('worker_failed', 'pandoc.worker', 'Pandoc Worker failed', active?.part))
        }
      }
      if (op.signal?.aborted) { abort(op); return }
      const { job } = op
      const transfers = [job.input.buffer as ArrayBuffer]
      if (wasm) transfers.push(wasm.buffer)
      if (job.kind === 'export') for (const file of job.files.values()) transfers.push(file.buffer as ArrayBuffer)
      let allocationBytes: number | undefined
      if (op.ownership) {
        op.input!.grow('Pandoc Worker controls', controlBytes)
        allocationBytes = op.ownership.accounting.availableBytes
        op.slice = op.ownership.accounting.offer('Pandoc writer', allocationBytes)
      }
      worker.postMessage({ id: op.id, job, wasm, maxHeapBytes, allocationBytes } satisfies PandocRequest, transfers)
    } catch (error) {
      if (active === op) retire(op, classified(error, 'worker_failed', 'pandoc.worker', op.part))
    }
  }
  function checkOpen(signal?: AbortSignal, part?: string) {
    if (disposed) throw failure('port_disposed', 'pandoc.worker', 'Pandoc port disposed')
    if (signal?.aborted) throw cancelled(part)
  }
  function observeSignal(signal?: AbortSignal, part?: string) {
    checkOpen(undefined, part)
    if (signal === undefined) return
    let observed: AbortSignal
    try { observed = AbortSignal.any([signal]) }
    catch { throw failure('invalid_contract', 'pandoc.worker', 'Expected an AbortSignal', part) }
    if (observed.aborted) throw cancelled(part)
    return observed
  }
  function run(job: PandocJob, observed?: AbortSignal, part?: string, ownership?: WriterOwnership, input?: RuntimeLease) {
    try { checkOpen(observed, part) } catch (error) { input?.release(); throw error }
    return new Promise<PandocAstResult | MathMlConversionResult>((resolve, reject) => {
      const stop = () => abort(op)
      const op: Pending = { id: ++nextId, job, signal: observed, part, resolve, reject, controller: new AbortController(), ownership, input,
        cleanup: () => observed?.removeEventListener('abort', stop) }
      observed?.addEventListener('abort', stop, { once: true })
      queue.add(op)
      pump()
    })
  }
  return {
    budget: Object.freeze(host),
    executionLimits: Object.freeze(maxHeapBytes === undefined ? {} : { maxHeapBytes }),
    async exportAst(ast, format, options, ownership) {
      const signal = observeSignal(options?.signal)
      const input = ownership?.accounting.reserve({})
      let job: ReturnType<typeof prepareExport>
      try { job = prepareExport(ast, format, options, host, ownership?.accounting, input) }
      catch (error) { input?.release(); throw classified(error, 'invalid_contract', 'pandoc.validate') }
      return await run(job, signal, undefined, ownership, input) as PandocAstResult
    },
    async convertMathMl(input, signal, ownership) {
      const observed = observeSignal(signal, input?.sourceId)
      let settled!: () => void
      const preparation = new Promise<void>(resolve => { settled = resolve })
      preparations.add(preparation)
      try {
        const transfer = ownership?.accounting.reserve({})
        let prepared: Awaited<ReturnType<typeof prepareMath>>
        try { prepared = await prepareMath(input, host, transfer, ownership?.accounting) }
        catch (error) { transfer?.release(); throw classified(error, 'invalid_contract', 'pandoc.math') }
        const { sourceId, ...job } = prepared
        // run either registers the job synchronously or releases its input.
        return run(job, observed, sourceId, ownership, transfer) as Promise<MathMlConversionResult>
      } finally { preparations.delete(preparation); settled() }
    },
    dispose() {
      if (!closing) {
        disposed = true
        closing = Promise.resolve().then(async () => {
          await Promise.all(preparations)
          await joining
          const owned = worker
          worker = undefined
          await owned?.terminate()
        })
        for (const op of queue) abort(op)
      }
      return closing
    },
  }
}
