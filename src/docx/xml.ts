import { SaxesParser, type SaxesTagNS } from 'saxes'
import { markupBytes } from '../pandoc/budget.js'
import { failure } from '../pandoc/error.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import type { RuntimeLease } from '../runtime-accounting.js'

export const word = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
export const invalidDocx = (message: string, part: string) => failure('conversion_failed', 'pandoc.export', message, part)
export interface XmlElement {
  tag: SaxesTagNS
  start: number
  openEnd: number
  end: number
  children: XmlElement[]
  parent?: XmlElement
}
export interface XmlPart {
  path: string
  source: string
  root: XmlElement
  elements: XmlElement[]
}
export function isElement(node: XmlElement | undefined, local: string, uri = word) {
  return node?.tag.uri === uri && node.tag.local === local
}
export function attribute(node: XmlElement | undefined, local: string, uri = word) {
  if (node) for (const attr of Object.values(node.tag.attributes)) if (attr.local === local && attr.uri === uri) return attr.value
}

// Saxes reports UTF-16 offsets into the original string. Keep lexical ranges so
// editing a few elements preserves untouched namespace scopes and extension XML.
export function parseXml(path: string, bytes: Uint8Array, budget: PandocAstBudget, owner?: RuntimeLease): XmlPart {
  owner?.grow('DOCX XML ranges and parser', markupBytes(bytes))
  const source = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
  const parser = new SaxesParser({ xmlns: true })
  const elements: XmlElement[] = [], stack: XmlElement[] = []
  let start = 0
  parser.on('xmldecl', declaration => {
    if (declaration.encoding && !/^utf-8$/i.test(declaration.encoding)) throw invalidDocx('Expected UTF-8 XML', path)
  })
  parser.on('doctype', () => { throw invalidDocx('Unexpected XML doctype', path) })
  parser.on('error', e => { throw invalidDocx('Malformed XML: ' + e.message, path) })
  parser.on('opentagstart', () => { start = source.lastIndexOf('<', parser.position - 1) })
  parser.on('opentag', tag => {
    if (stack.length >= budget.maxDepth || elements.length >= budget.maxNodes)
      throw failure('limit_exceeded', 'pandoc.export', 'DOCX XML exceeds structural limits', path)
    const parent = stack.at(-1)
    const node = { tag, start, openEnd: parser.position, end: 0, children: [], parent }
    parent?.children.push(node)
    elements.push(node)
    stack.push(node)
  })
  parser.on('closetag', () => { stack.pop()!.end = parser.position })
  parser.write(source).close()
  return { path, source, root: elements[0], elements }
}

export interface XmlEdit { start: number; end: number; value: string }
export function applyXmlEdits(part: XmlPart, edits: XmlEdit[], owner?: RuntimeLease) {
  let cursor = 0
  const pieces: string[] = []
  for (const { start, end, value } of edits.sort((a, b) => a.start - b.start || a.end - b.end)) {
    if (start < cursor || end < start || end > part.source.length) throw invalidDocx('Overlapping or invalid XML edits', part.path)
    owner?.grow('DOCX XML serialization', 128 + 4 * (start - cursor + value.length))
    pieces.push(part.source.slice(cursor, start), value)
    cursor = end
  }
  owner?.grow('DOCX XML serialization', 64 + 4 * (part.source.length - cursor))
  pieces.push(part.source.slice(cursor))
  return pieces.join('')
}
