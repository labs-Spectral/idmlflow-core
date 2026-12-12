import type { RuntimeLease } from '../runtime-accounting.js'
import type { DocxParts } from './package.js'
import { mainRelationships, relationshipEntries } from './opc.js'
import { applyXmlEdits, attribute, invalidDocx, isElement } from './xml.js'

const drawing = 'http://schemas.openxmlformats.org/drawingml/2006/main'
const office = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const relationships = 'http://schemas.openxmlformats.org/package/2006/relationships'
const noteRelationships = 'word/_rels/footnotes.xml.rels'

// Pandoc 3.9 gives a footnote drawing its generated main-story image ID but
// sometimes omits that relationship in the owning footnotes part.
export async function repairNoteImages(parts: DocxParts, owner?: RuntimeLease) {
  const ids = new Set<string>()
  await parts.xml('word/footnotes.xml', part => {
    for (const node of part.elements) {
      if (!isElement(node, 'blip', drawing)) continue
      const id = attribute(node, 'embed', office)
      if (id && !ids.has(id)) {
        owner?.grow('footnote image relationship ID', 128 + 2 * id.length)
        ids.add(id)
      }
    }
  })
  if (!ids.size) return
  const donor = new Map<string, string>()
  await parts.xml(mainRelationships, (part, scratch) => {
    for (const rel of relationshipEntries(part, scratch)) {
      const id = attribute(rel, 'Id', '')!
      const target = attribute(rel, 'Target', '')
      if (!ids.has(id) || attribute(rel, 'Type', '') !== office + '/image' ||
        (attribute(rel, 'TargetMode', '') ?? 'Internal') !== 'Internal' || !target) continue
      if (/^rId[0-9]+$/.test(id) && /^media\/rId[0-9]+\.(?:png|jpg|jpeg|gif|webp)$/i.test(target) &&
        target.slice('media/'.length, target.lastIndexOf('.')) === id && parts.has('word/' + target)) {
        owner?.grow('footnote image relationship target', 128 + 2 * target.length)
        donor.set(id, target)
      }
    }
  })
  await parts.xml(noteRelationships, (part, scratch) => {
    for (const rel of relationshipEntries(part, scratch)) {
      const id = attribute(rel, 'Id', '')!
      if (ids.has(id) && (attribute(rel, 'Type', '') !== office + '/image' ||
          (attribute(rel, 'TargetMode', '') ?? 'Internal') !== 'Internal'))
        throw invalidDocx('Conflicting footnote image relationship', part.path)
      ids.delete(id)
    }
    if (!ids.size) return
    const additions: string[] = []
    for (const id of ids) {
      const target = donor.get(id)
      if (!target) throw invalidDocx('Missing generated footnote image relationship', part.path)
      scratch?.grow('footnote image relationship XML', 1024 + 4 * (id.length + target.length))
      additions.push('<Relationship xmlns="' + relationships + '" Id="' + id + '" Type="' + office + '/image" Target="' + target + '"/>')
    }
    const root = part.root
    const at = root.tag.isSelfClosing ? root.openEnd - 2 : part.source.lastIndexOf('</', root.end - 1)
    const value = additions.join('')
    return applyXmlEdits(part, [{ start: at, end: root.tag.isSelfClosing ? root.end : at,
      value: root.tag.isSelfClosing ? '>' + value + '</' + root.tag.name + '>' : value }], scratch)
  })
}
