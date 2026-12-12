import type { ReadonlyResourceManifest } from '../client.js'
import { isContract } from '../generated/contracts.js'
import { snapshotJson, chargeSnapshot } from '../pandoc/budget.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import { sha256 } from '../projection-files.js'
import type { ResourceHost, ResourceRequest, ResourceSupply } from '../resource-host.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { fixedByteView } from '../wasm/bytes.js'
import { integrity, invalid, limit } from './budget.js'
import type { ObservedResource } from './types.js'

/** Observe the exact owned copy given to native and the writer, including non-renderable image data. */
export class ObservedHost implements ResourceHost {
  private readonly entries = new Map<string, ReadonlyResourceManifest[number]>()
  private readonly seen = new Map<string, ObservedResource>()
  private readonly pending = new Set<Promise<ResourceSupply>>()
  private failed?: { error: unknown }
  constructor(
    manifest: ReadonlyResourceManifest,
    private readonly supply: ResourceHost['read'],
    private readonly spend: (n: number) => void,
    private readonly countRead: (n: number) => void,
    private readonly budget: PandocAstBudget,
    private readonly accounting?: RuntimeAccounting,
    private readonly owner?: RuntimeLease
  ) {
    for (const e of manifest) {
      if (this.entries.has(e.resourceId)) throw invalid('Duplicate manifest resource identity')
      owner?.grow('composition observer index', 192)
      this.entries.set(e.resourceId, e)
    }
  }
  get observations() {
    return [...this.seen.values()].sort((a, b) =>
      a.resourceId < b.resourceId ? -1 : a.resourceId > b.resourceId ? 1 : 0
    )
  }
  assertValid() {
    if (this.failed) throw this.failed.error
  }
  async settle() {
    await Promise.allSettled(this.pending)
  }
  read(request: ResourceRequest, signal: AbortSignal) {
    const work = this.observe(request, signal)
    this.pending.add(work)
    void work.then(
      () => this.pending.delete(work),
      (error) => {
        this.failed ??= { error }
        this.pending.delete(work)
      }
    )
    return work
  }
  private async observe(request: ResourceRequest, signal: AbortSignal): Promise<ResourceSupply> {
    signal.throwIfAborted()
    const entry = this.entries.get(request.resourceId)
    if (!entry || !Number.isSafeInteger(entry.byteLength) || entry.byteLength < 0)
      throw invalid('Resource outside the selected manifest')
    if (entry.byteLength > Math.min(request.maxBytes, this.budget.maxInputBytes))
      throw limit('Resource exceeds available byte budget')
    this.spend(entry.byteLength)
    const lease = this.accounting?.reserve({ 'composition observed resource copy': entry.byteLength })
    let transfer = false
    try {
      const reply = await this.supply(request, signal)
      const status = reply.status
      const release = status === 'ok' ? reply.release : undefined
      if (status === 'ok' && typeof release !== 'function') throw invalid('Expected an owned resource lease')
      try {
        signal.throwIfAborted()
        if (
          reply.sessionId !== request.sessionId ||
          reply.generation !== request.generation ||
          reply.jobId !== request.jobId ||
          reply.resourceId !== request.resourceId ||
          reply.purpose !== request.purpose ||
          reply.maxBytes !== request.maxBytes
        )
          throw invalid('Mismatched scoped resource reply')
        let owned: Uint8Array<ArrayBuffer> | undefined,
          digest: string | null = null
        let refusal: Extract<ResourceSupply, { diagnostic: unknown }> | undefined
        if (status === 'ok') {
          const view = fixedByteView(reply.bytes)
          if (
            reply.ownership !== 'transfer' ||
            !view ||
            view.byteOffset !== 0 ||
            view.buffer.byteLength !== view.byteLength ||
            view.byteLength !== entry.byteLength ||
            reply.byteLength !== entry.byteLength
          )
            throw invalid('Invalid scoped resource length or ownership')
          this.countRead(view.length)
          owned = new Uint8Array(view)
          digest = await sha256(owned, this.accounting)
          if (entry.sha256 != null && entry.sha256 !== digest)
            throw integrity('Manifest digest differs from observed resource')
        } else {
          const captured = snapshotJson(reply.diagnostic, this.budget, chargeSnapshot(lease)).snapshot
          if (!['missing', 'ambiguous', 'limit', 'cancelled'].includes(status) || !isContract('Diagnostic', captured))
            throw invalid('Invalid scoped resource refusal')
          refusal = {
            ...request,
            status,
            diagnostic: { ...captured, part: captured.part ?? null, locator: captured.locator ?? null },
          }
        }
        signal.throwIfAborted()
        const previous = this.seen.get(entry.resourceId)
        if (previous && (previous.sha256 !== digest || previous.status !== status))
          throw integrity('Resource changed between qualified reads')
        if (!previous) {
          this.owner?.grow('observed resource identity', 384)
          this.seen.set(entry.resourceId, {
            resourceId: entry.resourceId,
            relativePath: entry.relativePath,
            status,
            sha256: digest,
            byteLength: owned?.length ?? null,
          })
        }
        if (refusal) return refusal
        transfer = true
        return {
          ...request,
          status: 'ok',
          bytes: owned!,
          byteLength: entry.byteLength,
          ownership: 'transfer',
          release: () => lease?.release(),
        }
      } finally {
        try {
          release?.call(reply)
        } catch (error) {
          transfer = false
          throw error
        }
      }
    } finally {
      if (!transfer) lease?.release()
    }
  }
}
