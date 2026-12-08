import type { ReadonlyResourceManifest } from '../client.js'
import type { Limits, ResourceNeed, SuppliedResource } from '../generated/contracts.js'
import { isContract } from '../generated/contracts.js'
import { byteViewLength } from '../wasm/bytes.js'
import type { ResourceHost, ResourceRequest } from '../resource-host.js'
import { PandocError } from '../pandoc/error.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { failure, type Envelope, type ResourceReply } from './protocol.js'

const typedArray = Object.getPrototypeOf(Uint8Array.prototype)
const backingBuffer = Object.getOwnPropertyDescriptor(typedArray, 'buffer')!.get!
const byteOffset = Object.getOwnPropertyDescriptor(typedArray, 'byteOffset')!.get!
const bufferLength = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength')!.get!

// Pre-sized JS number array (8 B/element), validation slots, UTF-16 JSON
// (up to four code units per byte) and encoder/serializer working copies.
function chargeSupply(lease: RuntimeLease, size: number, resourceId: string) {
  lease.grow('resource number array, validation and JSON wire', 40 * size + 512 + 16 * resourceId.length)
}

/** The low-level supplyResource method receives a number array directly from its caller. */
export function captureSupply(supplied: SuppliedResource, lease: RuntimeLease): SuppliedResource {
  if (!supplied || typeof supplied !== 'object') throw failure('invalid_contract', 'Invalid resource supply')
  for (const key in supplied) {
    if (Object.hasOwn(supplied, key) && !['resourceId', 'generation', 'byteLength', 'bytes'].includes(key))
      throw failure('invalid_contract', 'Unknown resource supply field')
  }
  const { resourceId, generation, byteLength, bytes } = supplied
  if (typeof resourceId !== 'string' || !Number.isSafeInteger(generation) || !Number.isSafeInteger(byteLength) || !Array.isArray(bytes))
    throw failure('invalid_contract', 'Invalid resource supply')
  const size = bytes.length
  chargeSupply(lease, size, resourceId)
  lease.grow('captured resource supply array', 8 * size)
  const captured = new Array<number>(size)
  for (let i = 0; i < size; i++) {
    const byte = bytes[i]
    if (!Number.isInteger(byte) || byte < 0 || byte > 255) throw failure('invalid_contract', 'Invalid resource byte')
    captured[i] = byte
  }
  return { resourceId, generation, byteLength, bytes: captured }
}

/** A snapshot of the manifest actually submitted to open, scoped to the adopted document. */
export class HostResources {
  private readonly lengths: Map<string, number>
  private readonly maxResourceBytes: number
  private readonly index?: RuntimeLease
  constructor(private readonly host: ResourceHost, manifest: ReadonlyResourceManifest, limits: Limits, private readonly accounting?: RuntimeAccounting) {
    this.maxResourceBytes = Math.min(limits.maxPartBytes, limits.maxMediaCacheBytes)
    this.index = accounting?.reserve({})
    try {
      this.lengths = new Map()
      for (const { resourceId, byteLength } of manifest) {
        this.index?.grow('opened resource length index', 128 + 2 * resourceId.length)
        this.lengths.set(resourceId, byteLength)
      }
    } catch (error) { this.index?.release(); throw error }
  }
  dispose() { this.index?.release() }
  async read(id: Envelope, need: ResourceNeed, signal: AbortSignal, send: (reply: ResourceReply, transfer?: Transferable[], lease?: RuntimeLease) => void) {
    let owner: RuntimeLease | undefined
    let sent = false
    try {
      signal.throwIfAborted()
      if (!isContract('ResourceNeed', need)) throw failure('invalid_resource', 'Invalid native resource need', 'resources')
      const size = this.lengths.get(need.resourceId)
      if (size === undefined) throw failure('resource_missing', 'Resource is outside the opened manifest', 'resources')
      if (size > Math.min(need.maxBytes, this.maxResourceBytes)) throw failure('resource_limit', 'Requested resource exceeds budget', 'resources')
      const request: ResourceRequest = Object.freeze({ ...need, sessionId: id.sessionId, generation: id.generation, jobId: id.jobId })
      // An injected host may allocate its own transferable copy inside read().
      owner = this.accounting?.reserve({ 'resource host transfer buffer': size })
      const reply = await this.host.read(request, signal)
      try {
        if (signal.aborted) return
        if (reply.sessionId !== id.sessionId || reply.generation !== id.generation || reply.jobId !== id.jobId
            || reply.resourceId !== need.resourceId || reply.purpose !== need.purpose || reply.maxBytes !== need.maxBytes) {
          throw failure('stale_generation', 'Resource reply belongs to another request', 'resources')
        }
        if (reply.status !== 'ok') {
          if (!['missing', 'ambiguous', 'limit', 'cancelled'].includes(reply.status) || (!isContract('EngineError', reply.diagnostic) || !('message' in reply.diagnostic))) {
            throw failure('invalid_resource', 'Invalid resource refusal', 'resources')
          }
          throw { ...reply.diagnostic, code: 'resource_' + reply.status, severity: 'error' }
        }
        const bytes = reply.bytes
        if (reply.ownership !== 'transfer' || reply.byteLength !== size || byteViewLength(bytes) !== size || typeof reply.release !== 'function') {
          throw failure('invalid_resource', 'Expected an exact owned transfer buffer', 'resources')
        }
        const buffer: ArrayBuffer = backingBuffer.call(bytes)
        if (byteOffset.call(bytes) !== 0 || bufferLength.call(buffer) !== size) {
          throw failure('invalid_resource', 'Expected an exact owned transfer buffer', 'resources')
        }
        if (owner) chargeSupply(owner, size, need.resourceId)
        send({ bytes }, [buffer], owner)
        sent = true
        owner = undefined
      } finally { if (reply.status === 'ok') reply.release() }
    } catch (error) {
      if (sent) throw error // The Worker already has the buffer. Retire that generation on cleanup failure.
      if (error instanceof PandocError) error = error.diagnostic
      if (!signal.aborted) send({ error: isContract('EngineError', error) && 'message' in error ? error :
        failure('invalid_resource', String(error), 'resources') })
    } finally { owner?.release() }
  }
}
