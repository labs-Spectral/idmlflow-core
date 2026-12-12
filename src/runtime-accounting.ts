import { failure } from './pandoc/error.js'

export interface RuntimeAccounting {
  readonly maxBytes?: number
  readonly availableBytes: number
  reserve(charges: Readonly<Record<string, number>>): RuntimeLease
  offer(owner: string, bytes: number): RuntimeAllowance
}

export interface RuntimeLease {
  grow(owner: string, bytes: number): void
  release(): void
}

/** An exclusive slice for a synchronous allocating owner in another realm. */
export interface RuntimeAllowance {
  finish(peakBytes: number, retainedBytes: number): RuntimeLease
  release(): void
}

export function createRuntimeBudget(maxBytes: number): RuntimeAccounting & {
  readonly ownedBytes: number
  readonly peakBytes: number
} {
  if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0)
    throw failure('invalid_contract', 'pandoc.validate', 'Expected a positive shared byte limit')
  let owned = 0
  let peak = 0
  let offered = 0
  // Active offers in opening order partition time into intervals. Each entry
  // stores the highest observed ownership between its start and the next one.
  const windows: { peak: number }[] = []

  function checkCharge(owner: string, bytes: number, available: number) {
    if (!Number.isSafeInteger(bytes) || bytes < 0 || bytes > available)
      throw failure('limit_exceeded', 'pandoc.resources', 'Shared runtime capacity exceeded at ' + owner)
  }
  function observe(total: number) {
    peak = Math.max(peak, total)
    const current = windows.at(-1)
    if (current) current.peak = Math.max(current.peak, total)
  }
  function acquire(total: number): RuntimeLease {
    owned += total
    observe(owned)
    let released = false
    return {
      grow(owner, bytes) {
        if (released) throw failure('invalid_contract', 'pandoc.resources', 'Runtime lease is released')
        checkCharge(owner, bytes, maxBytes - owned - offered)
        total += bytes
        owned += bytes
        observe(owned)
      },
      release() {
        if (released) return
        released = true
        owned -= total
      },
    }
  }

  return {
    maxBytes,
    get availableBytes() { return maxBytes - owned - offered },
    get ownedBytes() { return owned },
    get peakBytes() { return peak },
    reserve(charges) {
      let total = 0
      for (const [owner, bytes] of Object.entries(charges)) {
        checkCharge(owner, bytes, this.availableBytes - total)
        total += bytes
      }
      return acquire(total)
    },
    offer(owner, bytes) {
      checkCharge(owner, bytes, this.availableBytes)
      const window = { peak: owned }
      windows.push(window)
      offered += bytes
      function close(high: number) {
        const start = windows.indexOf(window)
        if (start < 0) return
        // Only these intervals overlapped this offer. Carry its observed peak
        // into them before coalescing the interval at its opening boundary.
        for (let i = start; i < windows.length; i++) {
          windows[i].peak += high
          peak = Math.max(peak, windows[i].peak)
        }
        if (start > 0) windows[start - 1].peak = Math.max(windows[start - 1].peak, window.peak)
        windows.splice(start, 1)
        offered -= bytes
      }
      return {
        finish(high, retained) {
          if (!windows.includes(window)) throw failure('invalid_contract', 'pandoc.resources', 'Runtime allowance is closed')
          checkCharge(owner, high, bytes)
          checkCharge(owner, retained, high)
          close(high)
          return acquire(retained)
        },
        release() { close(0) },
      }
    },
  }
}
