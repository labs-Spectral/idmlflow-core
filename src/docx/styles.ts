import { attribute, isElement, type XmlPart } from './xml.js'
import type { RuntimeLease } from '../runtime-accounting.js'

// The primary name is the key that Pandoc accepts in custom-style. Keep
// reference ownership separate from auto-created styles in the writer output.
export function referenceParagraphStyles(part: XmlPart, owner?: RuntimeLease) {
  const names = new Map<string, string>()
  for (const style of part.root.children) {
    if (!isElement(style, 'style') || attribute(style, 'type') !== 'paragraph') continue
    const primary = attribute(style.children.find(child => isElement(child, 'name')), 'val')
    const id = attribute(style, 'styleId')
    if (primary && id) {
      owner?.grow('DOCX reference paragraph style name', 128 + 2 * (primary.length + id.length))
      names.set(primary, id)
    }
  }
  return names
}
