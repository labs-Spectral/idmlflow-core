import { measureJson, snapshotJson } from '../pandoc/budget.js'
import { PandocError } from '../pandoc/error.js'
import { failure } from '../worker/protocol.js'

export interface ResponseUse { peak: number, live: number }
export const responseLimit = () => failure('limit_exceeded', 'Native response exceeds shared capacity', 'bindings')

// A node covers its body, property bookkeeping and validator traversal scratch.
// Every element in a new array also needs its own reference-sized position.
// Keys are string nodes too. Count directly on serde's compact JSON before JSON.parse.
export const controlBytes = 8192
const slot = 64
const arrayPosition = 8
function wireGraph(json: string) {
  let bytes = 0
  let nodes = 0, members = 0
  for (let i = 0; i < json.length; i++) {
    const c = json.charCodeAt(i)
    if (c === 34) {
      nodes++
      bytes += slot
      while (++i < json.length && json.charCodeAt(i) !== 34) {
        if (json.charCodeAt(i) === 92 && json.charCodeAt(++i) === 117) i += 4
        bytes += 2
      }
    } else if (c === 91 || c === 123) { nodes++; bytes += slot }
    else if (c === 58) members++
    else if (c !== 44 && c !== 93 && c !== 125) {
      nodes++
      bytes += slot
      while (i + 1 < json.length && !',]}'.includes(json[i + 1])) i++
    }
  }
  // Every non-root JSON value is an object member or an array element. Nodes
  // also include each object key, so subtract both key and value per member.
  return bytes + arrayPosition * (nodes - 1 - 2 * members)
}

// Native outputs are plain serde values. Recount the outgoing SDK object because
// extensions may add receipts or replace a handle before the host clone.
function* fields(object: Record<string, unknown>) {
  for (const key in object) {
    if (!Object.hasOwn(object, key)) continue
    yield key
    yield object[key]
  }
}

export function graphBytes(value: unknown, left: number, skip?: (object: object) => boolean): number {
  const stack: { object: object, items: Iterator<unknown> }[] = []
  const active = new Set<object>()
  const seen = new Set<object>()
  let size = 0
  for (;;) {
    const object = value !== null && typeof value === 'object' ? value : undefined
    if (object && active.has(object)) throw responseLimit()
    if (!object || (!seen.has(object) && !skip?.(object))) {
      size += slot + (typeof value === 'string' ? 2 * value.length : 0)
      if (Array.isArray(object)) size += arrayPosition * object.length
      if (size > left) throw responseLimit()
      if (object) {
        seen.add(object)
        active.add(object)
        stack.push({ object, items: Array.isArray(object) ? object.values() : fields(object as Record<string, unknown>) })
      }
    }
    while (stack.length) {
      const frame = stack[stack.length - 1]
      const next = frame.items.next()
      if (!next.done) { value = next.value; break }
      active.delete(frame.object)
      stack.pop()
    }
    if (!stack.length) return size
  }
}

export class NativeResponses {
  live = 0
  private peak = 0
  private capacity = 0
  // Tokens distinguish live parsed/retained graphs from scopes that retired.
  // Weak keys let the graph go independently of this per-invocation meter.
  private owners: { index: number }[] = []
  private ownership = new WeakMap<object, { index: number }>()
  private owner() {
    const token = { index: this.owners.length }
    this.owners.push(token)
    return token
  }
  private owned = (value: object) => {
    const token = this.ownership.get(value)
    return token !== undefined && this.owners[token.index] === token
  }
  private refused = false
  grant(bytes: number) {
    if (!Number.isSafeInteger(bytes) || bytes < this.live) throw responseLimit()
    this.capacity = bytes
    this.peak = this.live
  }
  private use(bytes: number) {
    if (bytes > this.capacity - this.live || this.refused) this.fail()
    this.peak = Math.max(this.peak, this.live + bytes)
  }
  fail(): never { this.refused = true; throw responseLimit() }
  get failed() { return this.refused }
  checkpoint() {
    const base = this.live
    const count = this.owners.length
    return (...keep: unknown[]) => {
      this.live = base
      this.owners.length = count
      for (const value of keep) this.retain(value)
    }
  }
  retain(graph: unknown) {
    const owner = this.owner()
    try {
      const bytes = graphBytes(graph, this.capacity - this.live, value => {
        if (this.owned(value)) return true
        this.ownership.set(value, owner)
        return false
      })
      this.use(bytes)
      this.live += bytes
    } catch { this.fail() }
  }
  // The caller retains both source graphs first. Only the copied wrapper, a
  // fresh array body and its fixed number of positions are new allocations.
  admitArrayReplacement(wrapper: object, length: number) {
    if (!Number.isSafeInteger(length) || length < 0 || length > 0xffff_ffff) this.fail()
    try {
      const shell = graphBytes(wrapper, this.capacity - this.live, object => object !== wrapper && this.owned(object))
      this.use(shell + slot + arrayPosition * length)
    } catch { this.fail() }
  }
  withJsonInput<T>(args: unknown[], call: (snapshot: unknown[]) => T): T {
    const headroom = this.capacity - this.live
    const budget = { maxInputBytes: headroom, maxNodes: Math.floor(headroom / 128), maxDepth: Number.MAX_SAFE_INTEGER }
    let held = 0
    let snapshot: unknown[]
    try {
      let bytesNeeded = 0
      // A shared body remains one object in JS. JSON snapshots and the UTF-8
      // wire expand it at every occurrence. Verify the whole expansion first.
      measureJson(args, budget, (bytes, nodes) => {
        bytesNeeded += 8 * bytes + 128 * nodes
        if (bytesNeeded > headroom) this.fail()
      })
      this.use(bytesNeeded)
      held = bytesNeeded
      this.live += held
      let remaining = held
      const captured = snapshotJson(args, budget, (bytes, nodes) => {
        remaining -= 8 * bytes + 128 * nodes
        if (remaining < 0) this.fail()
      })
      snapshot = captured.snapshot as unknown[]
    } catch (error) {
      this.live -= held
      if (error instanceof PandocError) {
        if (error.diagnostic.code === 'limit_exceeded') this.fail()
        throw failure('invalid_contract', 'Expected native JSON data properties', 'bindings')
      }
      throw error
    }
    try { return call(snapshot) }
    finally { this.live -= held }
  }
  get wireLimit() {
    if (this.refused) this.fail()
    // Native UTF-8 return, decoder working bytes and UTF-16 string.
    return Math.min(0xffff_ffff, Math.floor((this.capacity - this.live) / 4))
  }
  parse(json: string, reviver: (key: string, value: unknown) => unknown) {
    if (!json) this.fail()
    let utf8Bytes = json.length
    for (let i = 0; i < json.length; i++) {
      const c = json.charCodeAt(i)
      if (c >= 0xd800 && c <= 0xdbff) { utf8Bytes += 2; i++ }
      else if (c >= 0x800) utf8Bytes += 2
      else if (c >= 0x80) utf8Bytes++
    }
    const wire = 4 * utf8Bytes
    this.use(wire)
    const weight = wireGraph(json)
    this.use(wire + weight)
    this.live += weight
    const owner = this.owner()
    return JSON.parse(json, (key, value) => {
      const checked = reviver(key, value)
      if (checked && typeof checked === 'object') this.ownership.set(checked, owner)
      return checked
    })
  }
  clone(value: unknown) {
    try {
      // Structured serialization scratch and the recipient's graph coexist
      // with the source. The Worker owns any extra, non-native extension fields.
      const headroom = this.capacity - this.live
      const source = graphBytes(value, headroom, this.owned)
      const bytes = graphBytes(value, Math.floor((headroom - source) / 2))
      this.use(source + 2 * bytes)
      return bytes
    } catch { return this.fail() }
  }
  report(live = this.live): ResponseUse {
    const usage = { peak: this.peak, live }
    this.capacity = 0
    return usage
  }
}

/** Small errors use the fixed envelope reserve and remain deliverable at zero headroom. */
export function fitsControl(value: unknown) {
  try { graphBytes(value, 2048); return true }
  catch { return false }
}
