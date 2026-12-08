import { isContract, type Limits, type Output, type ResourceEntry, type ResourceNeed } from './generated/contracts.js'
import type { SourceFile } from './assembly/zip-index.js'
import type { RuntimeAccounting } from './runtime-accounting.js'
import { failure } from './worker/protocol.js'

export interface ResourceRequest extends ResourceNeed { sessionId: string, jobId: number, generation: number }
export type ResourceRefusal = 'missing' | 'ambiguous' | 'limit' | 'cancelled'
export type ResourceSupply = ResourceRequest & (
  | { status: 'ok', ownership: 'transfer', byteLength: number, bytes: Uint8Array<ArrayBuffer>, release(): void }
  | { status: ResourceRefusal, diagnostic: Output.Diagnostic }
)
export interface ResourceHost {
  /** An ok lease owns a transferable copy. Release it after consuming/transferring it, also on failure. */
  read(request: ResourceRequest, signal: AbortSignal): Promise<ResourceSupply>
}

export function refusal(request: ResourceRequest, status: ResourceRefusal, message: string): ResourceSupply {
  return { ...request, status, diagnostic: failure('resource_' + status, message, 'resources') }
}

/** Shared across documents and pending reads of one assembly. Original Blobs belong to its file index. */
export class LeasePool {
  readonly lifetime = new AbortController()
  ownedBytes = 0
  private reservedBytes = 0
  private mediaBytes = 0
  private pendingReads = 0
  private drained?: Promise<void>
  private notifyDrained?: () => void

  whenReadsSettled(): Promise<void> {
    if (!this.pendingReads) return Promise.resolve()
    return this.drained ??= new Promise(resolve => { this.notifyDrained = resolve })
  }
  constructor(private readonly limits: Limits, private readonly accounting?: RuntimeAccounting) {}

  dispose(retireIndex: () => void) {
    this.lifetime.abort()
    if (this.pendingReads) void this.whenReadsSettled().then(retireIndex)
    else retireIndex()
  }

  // Abort revokes ownership immediately. A Blob read can still finish later, so its
  // allocation cannot be reused until both the read and the lease have ended.
  private reserve(size: number, media: boolean, signal: AbortSignal, drop?: () => void) {
    if (size > this.limits.maxExpandedBytes - this.reservedBytes
        || (media && size > this.limits.maxMediaCacheBytes - this.mediaBytes)) return
    const shared = this.accounting?.reserve({ [media ? 'assembly resource bytes' : 'materialized IDML']: size })
    this.ownedBytes += size
    this.reservedBytes += size
    if (media) this.mediaBytes += size
    let owned = true
    let reading = true
    this.pendingReads++
    const uncharge = () => {
      shared?.release()
      this.reservedBytes -= size
      if (media) this.mediaBytes -= size
    }
    const release = () => {
      if (!owned) return
      owned = false
      this.ownedBytes -= size
      drop?.()
      signal.removeEventListener('abort', release)
      if (!reading) uncharge()
    }
    signal.addEventListener('abort', release, { once: true })
    return { release, finishRead: () => {
      reading = false
      if (--this.pendingReads === 0) {
        this.notifyDrained?.()
        this.notifyDrained = undefined
        this.drained = undefined
      }
      if (!owned) uncharge()
    } }
  }

  async readPackage(file: SourceFile, signal: AbortSignal) {
    signal.throwIfAborted()
    let owned: Uint8Array<ArrayBuffer> = new Uint8Array(0)
    const reserve = this.reserve(file.size, false, signal, () => { owned = new Uint8Array(0) })
    if (!reserve) throw failure('limit_exceeded', 'In-flight assembly bytes exceed the budget', 'assembly')
    try {
      const bytes = await file.read(signal)
      signal.throwIfAborted()
      if (bytes.length !== file.size) throw failure('invalid_resource', 'IDML length changed', 'assembly')
      if (!this.accounting) {
        // Legacy standalone reads hand ownership directly to the caller.
        reserve.release()
        return { bytes, release() {} }
      }
      owned = bytes
      return { get bytes() { return owned }, release: reserve.release }
    } catch (error) {
      reserve.release()
      throw error
    } finally { reserve.finishRead() }
  }

  async read(request: ResourceRequest, signal: AbortSignal, entry: ResourceEntry | undefined, file: SourceFile | undefined): Promise<ResourceSupply> {
    request = { ...request }
    const { resourceId, purpose, maxBytes } = request
    const active = AbortSignal.any([this.lifetime.signal, signal])
    if (active.aborted) return refusal(request, 'cancelled', 'Resource read cancelled')
    if (!Number.isSafeInteger(request.generation) || request.generation <= 0 || !Number.isSafeInteger(request.jobId)
        || request.jobId <= 0 || typeof request.sessionId !== 'string' || !request.sessionId || !isContract('ResourceNeed', { resourceId, purpose, maxBytes })) {
      throw failure('invalid_contract', 'Invalid resource request', 'resources')
    }
    if (!entry || !file) return refusal(request, 'missing', 'Unknown resource in this document manifest')
    const size = entry.byteLength
    if (size > Math.min(maxBytes, this.limits.maxPartBytes)) return refusal(request, 'limit', 'Resource exceeds part budget')
    let owned = new Uint8Array(0)
    const reserve = this.reserve(size, true, active, () => { owned = new Uint8Array(0) })
    if (!reserve) return refusal(request, 'limit', 'Resource lease budget exceeded')
    const { release } = reserve
    try {
      const bytes = await file.read(active)
      if (active.aborted) { release(); return refusal(request, 'cancelled', 'Resource read cancelled') }
      if (bytes.byteLength !== size) throw failure('invalid_resource', 'Actual and manifest lengths differ', 'resources')
      owned = bytes
      return { ...request, status: 'ok', ownership: 'transfer', byteLength: size, get bytes() { return owned }, release }
    } catch (error) {
      release()
      if (active.aborted) return refusal(request, 'cancelled', 'Resource read cancelled')
      throw error
    } finally { reserve.finishRead() }
  }
}
