import { attribute, invalidDocx, isElement, type XmlPart } from './xml.js'
import type { RuntimeLease } from '../runtime-accounting.js'

export interface DocxReference {
  paragraphs: Map<string, string>
  marker?: string
  bookmarks: Set<string>
}
export const privateBookmarkName = /^IdmlNote[0-9]+$/i

// The primary name is the key that Pandoc accepts in custom-style. Keep
// reference ownership separate from auto-created styles in the writer output.
export function readReferenceStyles(part: XmlPart, refs: DocxReference, owner?: RuntimeLease) {
  for (const style of part.root.children) {
    if (!isElement(style, 'style')) continue
    const family = attribute(style, 'type')
    const primary = attribute(style.children.find(child => isElement(child, 'name')), 'val')
    const id = attribute(style, 'styleId')
    if (!primary || !id) continue
    if (family === 'paragraph') {
      if (primary === 'Footnote Text' && refs.paragraphs.has(primary)) throw invalidDocx('Ambiguous native note paragraph style', part.path)
      owner?.grow('DOCX reference paragraph style name', 128 + 2 * (primary.length + id.length))
      refs.paragraphs.set(primary, id)
    } else if (family === 'character' && primary === 'Footnote Reference') {
      if (refs.marker) throw invalidDocx('Ambiguous native note marker style', part.path)
      owner?.grow('DOCX reference marker style ID', 64 + 2 * id.length)
      refs.marker = id
    }
  }
}
export function reserveReferenceBookmarks(part: XmlPart, refs: DocxReference, owner?: RuntimeLease) {
  for (const node of part.elements) {
    if (!isElement(node, 'bookmarkStart')) continue
    const name = attribute(node, 'name')
    if (name && privateBookmarkName.test(name)) {
      owner?.grow('DOCX reference bookmark collision index', 128 + 2 * name.length)
      refs.bookmarks.add(name.toLowerCase())
    }
  }
}
