// Rust's generated x-handle annotations identify capabilities, including nested ones
// in policies, math supplements and editorial projections. Arbitrary JSON stays data.
import input from '../generated/input.schema.json' with { type: 'json' }
import output from '../generated/output.schema.json' with { type: 'json' }
import { failure, type Operation } from './protocol.js'

interface Node {
  $ref?: string
  'x-handle'?: string
  const?: unknown
  properties?: Record<string, Node>
  items?: Node | Node[]
  additionalProperties?: Node | boolean
  oneOf?: Node[]
  anyOf?: Node[]
  allOf?: Node[]
}
type HandleVisitor = (id: object, type: string) => void

function handleFields(definitions: Record<string, Node>) {
  const names = new Set<string>()
  function relevant(node: Node): boolean {
    if (!node || typeof node !== 'object') return false
    if (node.$ref) return names.has(node.$ref.slice('#/definitions/'.length))
    if (node['x-handle']) return true
    return Object.values(node).some(relevant)
  }
  // Compute reachability once, including recursive projection metadata.
  let previous: number
  do {
    previous = names.size
    for (const [name, node] of Object.entries(definitions)) {
      if (!names.has(name) && relevant(node)) names.add(name)
    }
  } while (names.size !== previous)
  const reachable = new WeakMap<Node, boolean>()
  function visit(node: Node, value: unknown, fn: HandleVisitor) {
    if (!value || typeof value !== 'object' || !node || typeof node !== 'object') return
    if (!reachable.has(node)) reachable.set(node, relevant(node))
    if (!reachable.get(node)) return
    if (node.$ref) return visit(definitions[node.$ref.slice('#/definitions/'.length)], value, fn)
    if (node['x-handle']) return fn(value, node['x-handle'])
    const record = value as Record<string, unknown>
    if (Object.entries(node.properties ?? {}).some(([key, field]) => typeof field === 'object' && 'const' in field && record[key] !== field.const)) return
    for (const branch of node.oneOf ?? node.anyOf ?? node.allOf ?? []) visit(branch, value, fn)
    if (Array.isArray(node.items)) node.items.forEach((field, i) => visit(field, record[i], fn))
    else if (node.items && Array.isArray(value)) {
      const field = node.items
      if (relevant(field)) for (const item of value) visit(field, item, fn)
    }
    for (const [key, field] of Object.entries(node.properties ?? {})) visit(field, record[key], fn)
    const field = node.additionalProperties
    if (field && typeof field === 'object' && relevant(field)) {
      for (const [key, item] of Object.entries(record)) {
        if (!Object.hasOwn(node.properties ?? {}, key)) visit(field, item, fn)
      }
    }
  }
  return (name: string, value: unknown, fn: HandleVisitor) => visit(definitions[name], value, fn)
}
const argumentsOf = handleFields(input.definitions as unknown as Record<string, Node>)
const resultOf = handleFields(output.definitions as unknown as Record<string, Node>)

export function arity(operation: Operation): number {
  return input.definitions[`args_${operation}`].maxItems
}
export class HandleOwnership {
  private handles = new WeakMap<object, string>()
  check(operation: Operation, args: unknown[]) {
    argumentsOf('args_' + operation, args, (id, type) => {
      if (this.handles.get(id) !== type) throw failure('invalid_handle', 'Handle belongs to another client or Worker generation')
    })
  }
  adopt(operation: Operation, output: unknown) {
    resultOf('result_' + operation, output, (id, type) => {
      Object.freeze(id)
      this.handles.set(id, type)
    })
  }
  reset() { this.handles = new WeakMap() }
}
