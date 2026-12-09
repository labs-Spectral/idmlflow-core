import type { RuntimeLease } from '../runtime-accounting.js'
import { attribute, invalidDocx, isElement, type XmlPart } from './xml.js'

const contentTypes = 'http://schemas.openxmlformats.org/package/2006/content-types'
const relationships = 'http://schemas.openxmlformats.org/package/2006/relationships'
const wordType = 'application/vnd.openxmlformats-officedocument.wordprocessingml.'
const storyTypes = new Set(['document.main', 'document.glossary', 'header', 'footer', 'comments', 'footnotes', 'endnotes']
  .map(kind => wordType + kind + '+xml'))

// OPC part names and extensions, independent of ZIP order or file naming conventions.
export function readContentTypes(part: XmlPart, owner?: RuntimeLease) {
  if (!isElement(part.root, 'Types', contentTypes)) throw invalidDocx('Invalid DOCX content types root', part.path)
  const overrides = new Map<string, string>(), defaults = new Map<string, string>()
  for (const node of part.root.children) {
    const override = isElement(node, 'Override', contentTypes)
    if (!override && !isElement(node, 'Default', contentTypes)) continue
    const raw = attribute(node, override ? 'PartName' : 'Extension', '')
    const value = attribute(node, 'ContentType', '')
    if (!raw || !value || (override && !raw.startsWith('/'))) throw invalidDocx('Missing DOCX content type declaration', part.path)
    owner?.grow('DOCX content type index', 160 + 4 * raw.length + 2 * value.length)
    const key = override ? raw.slice(1) : raw.toLowerCase()
    const table = override ? overrides : defaults
    if (table.has(key)) throw invalidDocx('Duplicate DOCX content type declaration', part.path)
    table.set(key, value)
  }
  function typeOf(path: string) {
    const declared = overrides.get(path)
    if (declared !== undefined) return declared
    const dot = path.lastIndexOf('.')
    if (dot > path.lastIndexOf('/')) return defaults.get(path.slice(dot + 1).toLowerCase())
  }
  return {
    typeOf,
    isStory(path: string) { return storyTypes.has(typeOf(path) ?? '') },
    isDocument(path: string) { return typeOf(path) === wordType + 'document.main+xml' },
  }
}

// Relationship Id is an XML Schema ID (XML 1.0 NCName: Name without colons).
const nameStart = 'A-Z_a-z\\u00C0-\\u00D6\\u00D8-\\u00F6\\u00F8-\\u02FF\\u0370-\\u037D\\u037F-\\u1FFF\\u200C-\\u200D\\u2070-\\u218F\\u2C00-\\u2FEF\\u3001-\\uD7FF\\uF900-\\uFDCF\\uFDF0-\\uFFFD\\u{10000}-\\u{EFFFF}'
const relationshipId = new RegExp('^[' + nameStart + '][' + nameStart + '0-9.\\u00B7\\u0300-\\u036F\\u203F-\\u2040-]*$', 'u')
const officeRelations = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/'
const storyRelations = new Set(['header', 'footer', 'endnotes', 'comments', 'glossaryDocument'].map(kind => officeRelations + kind))

function documentStoryPath(target: string | undefined, mode: string, part: string) {
  if (!target || mode !== 'Internal' || /[\\?#]/.test(target) || /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(target))
    throw invalidDocx('Invalid internal Word story relationship target', part)
  // Target URIs are relative to the source part (word/document.xml), including
  // when a header resides in a different directory of the package.
  const resolved = new URL(target, 'https://package.invalid/word/document.xml')
  if (resolved.origin !== 'https://package.invalid') throw invalidDocx('External Word story target in internal relationship', part)
  return resolved.pathname.slice(1)
}

export function checkFootnoteRelationship(part: XmlPart, scratch?: RuntimeLease, onStory?: (path: string) => void) {
  if (!isElement(part.root, 'Relationships', relationships)) throw invalidDocx('Invalid DOCX relationships root', part.path)
  const ids = new Set<string>()
  let found = false
  for (const rel of part.root.children) {
    if (!isElement(rel, 'Relationship', relationships)) continue
    const id = attribute(rel, 'Id', '')
    if (!id || !relationshipId.test(id) || ids.has(id)) throw invalidDocx('Invalid or duplicate DOCX relationship ID', part.path)
    scratch?.grow('DOCX relationship ID index', 128)
    ids.add(id)
    const type = attribute(rel, 'Type', '')
    const mode = attribute(rel, 'TargetMode', '') ?? 'Internal'
    const target = attribute(rel, 'Target', '')
    if (onStory && type && storyRelations.has(type)) onStory(documentStoryPath(target, mode, part.path))
    if (type !== officeRelations + 'footnotes') continue
    if (found || mode !== 'Internal' || !['footnotes.xml', '/word/footnotes.xml'].includes(target ?? ''))
      throw invalidDocx('Unexpected native footnotes relationship', part.path)
    found = true
  }
  if (!found) throw invalidDocx('Missing native footnotes relationship', part.path)
}
