import { controlBytes, fitsControl, graphBytes, responseLimit } from '../wasm/response.js'
import { validResult } from '../generated/validation.js'
import type { RequestOptions, WorkerPort } from '../client.js'
import type { DocumentId, Handle, StageRef } from '../generated/contracts.js'
import type { HostResources } from './host-resources.js'
import type { RuntimeAccounting, RuntimeAllowance, RuntimeLease } from '../runtime-accounting.js'
import { HandleOwnership } from './handles.js'
import { failure, sameJob, type Envelope, type Operation, type SdkOutput, type WorkerResponse } from './protocol.js'

interface Pending {
  id: Envelope
  operation: Operation
  options: RequestOptions
  observed?: AbortSignal
  abort: () => void
  resolve: (output: SdkOutput<unknown>) => void
  reject: (error: unknown) => void
  checkpoint: number
  controller: AbortController
  resources?: HostResources
  document?: DocumentId
  lease?: RuntimeLease
  transfer?: RuntimeLease
  awaitingConsume?: number
  read?: Promise<void>
  slice?: RuntimeAllowance
  retained?: RuntimeLease
  retainedBytes?: number
}
const abortError = () => new DOMException('IDML job aborted', 'AbortError')

export class Lifecycle {
  private readonly sessionId = crypto.randomUUID()
  private generation = 1
  private sequence = 0
  private disposed = false
  private worker?: WorkerPort
  private creating?: Promise<WorkerPort | undefined>
  private joining?: Promise<void>
  private pending?: Pending
  private ownership = new HandleOwnership()
  private documents = new Map<number, { id: DocumentId, resources: HostResources }>()
  constructor(private readonly factory: () => WorkerPort, private readonly assetUrl?: string, private readonly maxHeapBytes?: number, private readonly accounting?: RuntimeAccounting) {}

  private take(): Pending | undefined {
    const job = this.pending
    this.pending = undefined
    job?.controller.abort()
    job?.observed?.removeEventListener('abort', job.abort)
    return job
  }
  private grant(job: Pending) {
    if (!this.accounting) return {}
    const bytes = this.accounting.availableBytes
    job.slice = this.accounting.offer('native response', bytes)
    return { responseBytes: bytes + (job.retainedBytes ?? 0) }
  }
  private reconcile(job: Pending, reply: WorkerResponse) {
    if (!this.accounting) return
    if (!job.slice || !reply.responseUse) throw new Error('Missing native response accounting')
    const { peak, live } = reply.responseUse
    if (!Number.isSafeInteger(peak) || !Number.isSafeInteger(live) || live < 0 || peak < live)
      throw new Error('Invalid native response accounting')
    job.slice.finish(Math.max(0, peak - (job.retainedBytes ?? 0)), 0).release()
    job.retained?.release()
    job.retained = this.accounting.reserve({ 'retained native response': live })
    job.retainedBytes = live
    job.slice = undefined
  }
  private retire(job: Pending) {
    job.slice?.release()
    job.retained?.release()
    job.lease?.release()
    job.transfer?.release()
    if (job.operation === 'open') job.resources?.dispose()
    return job
  }
  private reset(reason: unknown) {
    if (this.joining) return this.joining
    const worker = this.worker, creating = this.creating
    this.worker = undefined
    this.generation++
    this.ownership.reset()
    const documents = this.documents
    this.documents = new Map()
    let resolve!: () => void, reject!: (error: unknown) => void
    const joined = new Promise<void>((ok, fail) => { resolve = ok; reject = fail })
    this.joining = joined
    // An unsolicited crash with no pending caller also records its teardown failure.
    void joined.catch(() => {})
    const job = this.take()
    const finish = () => {
      for (const doc of documents.values()) doc.resources.dispose()
      this.joining = undefined
      if (job) this.retire(job).reject(reason)
      resolve()
    }
    const failed = (cause: unknown) => {
      const error = failure('worker_failed', 'Worker termination failed: ' + String(cause))
      job?.reject(error)
      reject(error) // Retain the failed join. Starting a replacement is unsafe.
    }
    try {
      worker?.removeEventListener('message', this.message)
      worker?.removeEventListener('error', this.crash)
      worker?.removeEventListener('messageerror', this.crash)
      const teardown = creating ? creating.then(late => late?.terminate()) : worker?.terminate()
      if (this.accounting && job?.read) void Promise.all([teardown, job.read.catch(() => {})]).then(finish, failed)
      else if (teardown) void teardown.then(finish, failed)
      else finish()
    } catch (error) { failed(error) }
    return joined
  }
  private current(job: Pending) {
    if (this.pending !== job) return false
    if (!job.options.signal?.aborted) return true
    job.abort()
    return false
  }
  private crash = () => { void this.reset(failure('worker_failed', 'Worker execution or message delivery failed')) }
  private message = (event: Event) => {
    const reply = (event as MessageEvent<WorkerResponse>).data
    const job = this.pending
    if (!job || !reply || !sameJob(job.id, reply) || !this.current(job)) return
    try {
      if (reply.kind === 'progress') {
        if (reply.checkpoint !== job.checkpoint + 1) return
        job.checkpoint = reply.checkpoint
        this.reconcile(job, reply)
        job.options.onProgress?.(reply.progress)
        if (this.current(job)) this.worker!.postMessage({ ...job.id, kind: 'continue', checkpoint: reply.checkpoint, ...this.grant(job) })
      } else if (reply.kind === 'resourceRead') {
        if (reply.checkpoint !== job.checkpoint + 1) return
        job.checkpoint = reply.checkpoint
        this.reconcile(job, reply)
        if (!job.resources || !job.document || job.document.session !== reply.document.session || job.document.slot !== reply.document.slot) {
          throw new Error('Unexpected resource request for this document')
        }
        if (job.read || job.transfer) throw new Error('Overlapping resource requests')
        const resources = job.resources
        const read = Promise.resolve().then(() => resources.read(job.id, reply.need, job.controller.signal, (supply, transfer, lease) => {
          if (!this.current(job)) { lease?.release(); return }
          if ('bytes' in supply) job.awaitingConsume = reply.checkpoint
          job.transfer = lease
          if (this.accounting && 'error' in supply && !fitsControl(supply.error)) {
            try {
              const bytes = graphBytes(supply.error, Math.floor(this.accounting.availableBytes / 3))
              job.transfer = this.accounting.reserve({ 'resource refusal graph and clone': 3 * bytes })
            } catch { supply = { error: responseLimit() } }
          }
          try {
            this.worker!.postMessage({ ...job.id, kind: 'resourceReply', checkpoint: reply.checkpoint, supply, ...this.grant(job) }, transfer)
          } catch {
            // Delivery is uncertain. The join owns both the transfer and its
            // response allowance; a second reply would lose that ownership.
            this.crash()
          }
        }))
        job.read = read
        void read.then(() => { if (job.read === read) job.read = undefined }, () => { if (this.current(job)) this.crash() })
      } else if (reply.kind === 'resourceConsumed') {
        if (reply.checkpoint !== job.checkpoint || job.awaitingConsume !== reply.checkpoint) return
        job.awaitingConsume = undefined
        this.reconcile(job, reply)
        job.transfer?.release()
        job.transfer = undefined
        if (this.accounting) this.worker!.postMessage({ ...job.id, kind: 'continue', checkpoint: reply.checkpoint, ...this.grant(job) })
      } else if (reply.kind === 'error') {
        this.reconcile(job, reply)
        if (!validResult(job.operation, { error: reply.error })) throw new Error('Invalid Worker error')
        if (reply.fatal) this.reset(reply.error)
        else this.retire(this.take()!).reject(reply.error)
      } else if (reply.kind === 'result') {
        this.reconcile(job, reply)
        if (!reply.output || !Object.hasOwn(reply.output, 'value') || !validResult(job.operation, reply.output)) throw new Error('Invalid Worker result')
        // Retiring resource reads can synchronously notify integrator code.
        // Keep the job cancelable until those notifications have completed.
        job.controller.abort()
        if (!this.current(job)) return
        this.ownership.adopt(job.operation, reply.output)
        if (job.operation === 'open' && job.resources) {
          const id = reply.output.value as DocumentId
          this.documents.set(id.session, { id, resources: job.resources })
          job.resources = undefined // The adopted document now owns the index.
        }
        if (job.operation === 'release' && job.document) {
          this.documents.get(job.document.session)?.resources.dispose()
          this.documents.delete(job.document.session)
        }
        if (job.options.retainResponse && job.retained) {
          let retained: RuntimeLease | undefined = job.retained
          let size = job.retainedBytes!
          const accounting = this.accounting!
          const handoff = {
            keep(...values: unknown[]) {
              if (!retained) throw new Error('Native result lease is released')
              let bytes = 0
              for (const value of values) bytes += graphBytes(value, size - bytes)
              retained.release()
              retained = accounting.reserve({ 'retained native result fields': bytes })
              size = bytes
            },
            release() { retained?.release(); retained = undefined },
          }
          job.retained = undefined
          try {
            job.options.retainResponse(handoff)
            if (!this.current(job)) { handoff.release(); return }
          } catch (error) { handoff.release(); throw error }
        }
        this.retire(this.take()!).resolve(reply.output)
      } else throw new Error('Unknown Worker response')
    } catch (error) {
      this.reset(failure('worker_failed', String(error)))
    }
  }

  async run(operation: Operation, options: RequestOptions, prepare: (lease?: RuntimeLease) => { args: unknown[], transfers?: Transferable[], resources?: HostResources }) {
    if (this.joining) await this.joining
    if (this.disposed) throw failure('disposed', 'Client has been disposed')
    if (this.pending) throw failure('busy', 'Client already has an active job')
    if (options.signal?.aborted) throw abortError()
    const id: Envelope = { protocolVersion: 1, sessionId: this.sessionId, generation: this.generation,
      requestId: ++this.sequence, jobId: this.sequence }
    return new Promise<SdkOutput<unknown>>((resolve, reject) => {
      const abort = () => { void this.reset(abortError()) }
      const observed = options.signal && AbortSignal.any([options.signal])
      const job: Pending = { id, operation, options, observed, abort, resolve, reject, checkpoint: 0, controller: new AbortController() }
      this.pending = job
      observed?.addEventListener('abort', abort, { once: true })
      let payload: ReturnType<typeof prepare>
      try {
        job.lease = this.accounting?.reserve({})
        payload = prepare(job.lease)
        if (operation === 'open') job.resources = payload.resources
        else {
          this.ownership.check(operation, payload.args)
          const first = payload.args[0] as Handle | StageRef | undefined
          const handle = first && typeof first === 'object' && 'id' in first ? first.id : first
          const doc = handle && this.documents.get(handle.session)
          if (doc) { job.resources = doc.resources; job.document = doc.id }
        }
        job.lease?.grow('bounded native response controls', controlBytes)
      } catch (error) {
        if (this.pending === job) this.retire(this.take()!).reject(error)
        return
      }
      if (!this.current(job)) { this.retire(job); return }
      const creating = !this.worker
      try {
        if (!this.worker) {
          let supply!: (worker?: WorkerPort) => void
          this.creating = new Promise(resolve => { supply = resolve })
          let worker: WorkerPort
          try { worker = this.factory(); supply(worker) }
          finally { supply(); this.creating = undefined }
          if (this.pending !== job) return // reset already owns the late worker

          this.worker = worker
          this.worker.addEventListener('message', this.message)
          this.worker.addEventListener('error', this.crash)
          this.worker.addEventListener('messageerror', this.crash)
        }
        if (!this.current(job)) return
        this.worker.postMessage({ ...id, ...this.grant(job), kind: 'run', operation, args: payload.args, wasmAssetUrl: this.assetUrl, maxHeapBytes: this.maxHeapBytes, moduleInputs: options.moduleInputs, resourceHost: !!job.resources }, payload.transfers)
      } catch (error) {
        // A clone failure happens before message delivery and leaves existing native state intact.
        if (this.pending !== job) return
        if (error instanceof Error && error.name === 'DataCloneError') {
          const invalid = failure('invalid_contract', 'Worker arguments must be serializable')
          if (creating) this.reset(invalid)
          else this.retire(this.take()!).reject(invalid)
        } else this.reset(failure('worker_failed', String(error)))
      }
    })
  }
  async dispose() {
    if (!this.disposed) {
      this.disposed = true
      await this.reset(abortError())
    } else await this.joining
  }
}
