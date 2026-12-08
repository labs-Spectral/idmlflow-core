import type { RuntimeLease } from '../runtime-accounting.js'
import { failure } from './error.js'
import type { PandocAstBudget } from './types.js'

const keys = ['maxInputBytes', 'maxOutputBytes', 'maxDepth', 'maxNodes', 'maxFiles'] as const
export function effectiveBudget(request: PandocAstBudget, host?: PandocAstBudget): PandocAstBudget {
  const result = {} as PandocAstBudget
  for (const key of keys) {
    const value = request?.[key]
    if (!Number.isSafeInteger(value) || value < 1) throw failure('invalid_contract', 'pandoc.validate', 'Invalid Pandoc budget: ' + key)
    result[key] = host ? Math.min(value, host[key]) : value
  }
  return result
}

// Read the host data properties into owned JSON while counting their serialized
// representation. Only the resulting snapshot can reach the grammar and writer.
type JsonLimits = Pick<PandocAstBudget, 'maxInputBytes' | 'maxNodes' | 'maxDepth'>
export type JsonCharge = (bytes: number, nodes: number) => void
export function snapshotJson(value: unknown, budget: JsonLimits, charge?: JsonCharge) {
  return walkJson(value, budget, charge, true)
}
export function measureJson(value: unknown, budget: JsonLimits, charge: JsonCharge) {
  walkJson(value, budget, charge, false)
}
function walkJson(value: unknown, budget: JsonLimits, charge: JsonCharge | undefined, capture: boolean) {
  let bytes = 0
  let nodes = 0
  function limit(message: string): never { throw failure('limit_exceeded', 'pandoc.validate', message) }
  function invalid(message: string): never { throw failure('invalid_contract', 'pandoc.validate', message) }
  function add(size: number) {
    if (size > budget.maxInputBytes - bytes) limit('Pandoc input byte budget exceeded')
    charge?.(size, 0)
    bytes += size
  }
  function string(value: string) {
    if (value.length > budget.maxInputBytes - bytes) limit('Pandoc input byte budget exceeded')
    // Count the quoted UTF-8 wire before allocating a serialized copy. An
    // unpaired surrogate has a six-byte JSON escape, a scalar pair has four bytes.
    let size = 2
    for (let index = 0; index < value.length; index++) {
      const unit = value.charCodeAt(index)
      if (unit === 34 || unit === 92 || (unit >= 8 && unit <= 10) || unit === 12 || unit === 13) size += 2
      else if (unit < 32) size += 6
      else if (unit < 128) size++
      else if (unit < 2048) size += 2
      else if (unit >= 0xd800 && unit <= 0xdfff) {
        const next = value.charCodeAt(index + 1)
        if (unit <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) { size += 4; index++ }
        else size += 6
      } else size += 3
    }
    add(size)
  }
  function visit(value: unknown, depth: number): unknown {
    charge?.(0, 1)
    if (++nodes > budget.maxNodes || depth > budget.maxDepth) limit('Pandoc node or depth budget exceeded')
    if (typeof value === 'string') { string(value); return value }
    if (value === null || typeof value === 'boolean' || (typeof value === 'number' && Number.isFinite(value))) {
      add(JSON.stringify(value).length)
      return value
    }
    if (typeof value !== 'object' || value === null) invalid('Expected Pandoc JSON data')
    add(2)
    if (Array.isArray(value)) {
      const length: number = Object.getOwnPropertyDescriptor(value, 'length')!.value
      if (!Number.isSafeInteger(length) || length < 0 || length > budget.maxNodes - nodes) limit('Pandoc node budget exceeded')
      const snapshot: unknown[] | undefined = capture ? [] : undefined
      for (let index = 0; index < length; index++) {
        if (index) add(1)
        const prop = Object.getOwnPropertyDescriptor(value, index)
        if (!prop || !('value' in prop)) invalid('Expected a dense JSON array of data properties')
        const field = visit(prop.value, depth + 1)
        snapshot?.push(field)
      }
      return snapshot
    }
    if (Symbol.toStringTag in value || Object.prototype.toString.call(value) !== '[object Object]') invalid('Expected a JSON object')
    const snapshot: Record<string, unknown> | undefined = capture ? Object.create(null) : undefined
    let first = true
    for (const key in value) {
      const prop = Object.getOwnPropertyDescriptor(value, key)
      if (!prop?.enumerable) continue
      if (!('value' in prop)) invalid('Expected JSON data properties')
      add(first ? 1 : 2)
      first = false
      string(key)
      const field = visit(prop.value, depth + 1)
      if (snapshot) snapshot[key] = field
    }
    return snapshot
  }
  const snapshot = visit(value, 1)
  return { snapshot, bytes }
}

/** UTF-8 size without materializing the encoded buffer. Unpaired surrogates encode as U+FFFD. */
export function utf8Length(text: string) {
  let bytes = 0
  for (const scalar of text) {
    const n = scalar.codePointAt(0)!
    bytes += n < 128 ? 1 : n < 2048 ? 2 : n < 65536 ? 3 : 4
  }
  return bytes
}

export function chargeSnapshot(lease?: RuntimeLease) {
  return lease && ((bytes: number, nodes: number) => lease.grow('Pandoc JSON graph', 2 * bytes + 128 * nodes))
}

// Pandoc emits JSON itself. Count object/array bodies, keys and scalar values
// before decoding and parsing, allowing whitespace and escaped string content.
export function parsedJsonBytes(data: Uint8Array) {
  let nodes = 0, string = false
  for (let i = 0; i < data.length; i++) {
    const b = data[i]
    if (string) {
      if (b === 92) i++
      else if (b === 34) string = false
    } else if (b === 34) { nodes++; string = true }
    else if (b === 91 || b === 123) nodes++
    else if (b > 32 && b !== 44 && b !== 58 && b !== 93 && b !== 125) {
      nodes++
      while (i + 1 < data.length && data[i+1] > 32 && ![44,93,125].includes(data[i+1])) i++
    }
  }
  return 6 * data.length + 128 * nodes
}

// Allow for decoded characters and parser records at potential tag, entity
// and attribute boundaries. This is conservative for literal marker characters.
export function markupBytes(data: Uint8Array | string, html = false) {
  let markers = 1, whitespace = false
  for (let i = 0; i < data.length; i++) {
    const b = typeof data === 'string' ? data.charCodeAt(i) : data[i]
    const space = b === 32 || (b >= 9 && b <= 13)
    // HTML also allows attributes without equals signs. A whitespace run
    // can start a new attribute, even in an otherwise tiny opening tag.
    if (b === 60 || b === 61 || b === 38 || (html && ((space && !whitespace) || b === 47))) markers++
    whitespace = space
  }
  return 8 * data.length + 512 * markers
}
