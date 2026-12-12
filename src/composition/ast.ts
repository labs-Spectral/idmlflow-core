import type { PandocDocument } from '../pandoc/types.js'
import type { RuntimeLease } from '../runtime-accounting.js'
import { invalid } from './budget.js'

// Each chapter has its own short, ASCII bookmark namespace. Sequential names avoid
// Word's case folding and truncation of two distinct long source identifiers.
export function qualifyBody(document: PandocDocument, position: number, owner?: RuntimeLease) {
  const anchors = new Map<string, string>()
  const used = new Set<string>(),
    duplicates = new Set<string>(),
    linked = new Set<string>()
  let number = 0
  const prefix = 'ch' + (position + 1) + '_'
  function bookmark(id: string) {
    let name = anchors.get(id)
    if (!name) {
      name = prefix + 'a' + ++number
      owner?.grow('composition bookmark index', 192 + 2 * name.length)
      anchors.set(id, name)
    }
    return name
  }
  function visit(value: unknown) {
    if (value === null || typeof value !== 'object') return
    if (Array.isArray(value)) {
      // A Pandoc Attr is the unique triple (id, class list, key/value list).
      // This also covers table head/body/foot, row and cell attributes.
      if (
        value.length === 3 &&
        typeof value[0] === 'string' &&
        value[0] &&
        Array.isArray(value[1]) &&
        value[1].every((x) => typeof x === 'string') &&
        Array.isArray(value[2]) &&
        value[2].every((x) => Array.isArray(x) && x.length === 2 && x.every((s) => typeof s === 'string'))
      ) {
        const id = value[0]
        if (used.has(id)) {
          duplicates.add(id)
          value[0] = prefix + 'a' + ++number
        } else {
          used.add(id)
          value[0] = bookmark(id)
        }
        return
      }
      for (const child of value) visit(child)
    } else {
      const node = value as { t: string; c: unknown[] }
      if (node.t === 'Image' || node.t === 'Link') {
        const target = node.c[2] as string[]
        if (node.t === 'Image') {
          owner?.grow('composition scoped media path', 64 + 2 * (prefix.length + target[0].length))
          target[0] = prefix + target[0]
        } else if (target[0].startsWith('#')) {
          const id = target[0].slice(1)
          linked.add(id)
          target[0] = '#' + bookmark(id)
        }
      }
      for (const child of Object.values(value)) visit(child)
    }
  }
  visit(document.blocks)
  for (const id of linked) if (duplicates.has(id)) throw invalid('Ambiguous local hyperlink')
  if (anchors.size !== used.size) throw invalid('Missing chapter anchor for a local hyperlink')
  return prefix
}
