import { idLengthMessage, nameLengthMessage, reservedWordFamily, wordStyleLimit } from './word-compatibility.js'
import { applyXmlEdits, attribute, invalidDocx, isElement, word, type XmlEdit, type XmlElement, type XmlPart } from './xml.js'
import { defaultPrimary, displayKey, roleKey, validWordPrimary, type ResolvedWordStyle, type StyleFamily, type WordStyleName, type WordStyleReceipt } from './style-names.js'
import { failure } from '../pandoc/error.js'
import type { DocxParts } from './package.js'
import type { RuntimeLease } from '../runtime-accounting.js'
import { checkStyleRelationships, effectsPath, mainRelationships, readContentTypes, rootRelationships, stylePartTypes, stylesPath } from './opc.js'
export const privateBookmarkName = /^IdmlNote[0-9]+$/i

interface Definition {
  id?: string
  aliases: string[]
  family: string
  defaultedFamily: boolean
  primary?: string
  stockFirst: boolean
  custom: boolean
  native: boolean
  formatting?: Property[]
}
interface Property {
  uri: string
  local: string
  children: number
  attributes: { uri: string; local: string; value: string }[]
}
interface Index { ids: Map<string, Definition>; names: Map<string, Definition | null> }
export interface DocxReference {
  paragraphs: Map<string, string | null>
  marker?: string | null
  bookmarks: Set<string>
  styles?: Index
  effects?: Index
}

const xmlns = 'http://www.w3.org/2000/xmlns/'
function attributes(node: XmlElement) { return Object.values(node.tag.attributes).filter(a => a.uri !== xmlns) }

// Word formatting and style links are element/attribute records. Compare
// expanded names so equivalent namespace prefixes and attribute orders agree.
function styleFormatting(style: XmlElement, owner?: RuntimeLease) {
  const properties: Property[] = []
  function visit(node: XmlElement) {
    owner?.grow('Word formatting element', 160 + 2 * (node.tag.uri.length + node.tag.local.length))
    const attrs = attributes(node).map(({ uri, local, value }) => {
      owner?.grow('Word formatting attribute', 128 + 2 * (uri.length + local.length + value.length))
      return { uri, local, value }
    })
    attrs.sort((a, b) => {
      if (a.uri !== b.uri) return a.uri < b.uri ? -1 : 1
      return a.local < b.local ? -1 : a.local > b.local ? 1 : 0
    })
    properties.push({ uri: node.tag.uri, local: node.tag.local, children: node.children.length, attributes: attrs })
    for (const child of node.children) visit(child)
  }
  for (const child of style.children) {
    if (child.tag.uri === word && ['pPr', 'rPr', 'basedOn', 'next', 'link'].includes(child.tag.local)) visit(child)
  }
  return properties
}
function sameFormatting(expected: Property[], actual: Property[]) {
  return expected.length === actual.length && expected.every((a, i) => {
    const b = actual[i]
    return a.uri === b.uri && a.local === b.local && a.children === b.children &&
      a.attributes.length === b.attributes.length && a.attributes.every((attr, j) => {
        const other = b.attributes[j]
        return attr.uri === other.uri && attr.local === other.local && attr.value === other.value
      })
  })
}

// The pinned helper is a formatting contract. A different property, even
// inside a child of the stock style, requires the caller to bind it explicitly.
function stockFirst(style: XmlElement, part: XmlPart) {
  if (attribute(style, 'type') !== 'paragraph' || attribute(style, 'customStyle') !== '1' || attributes(style).length !== 3) return false
  const expected = [['name', 'First Paragraph'], ['basedOn', 'BodyText'], ['next', 'BodyText'], ['qFormat']]
  if (style.children.length !== expected.length) return false
  let cursor = style.openEnd
  for (const [i, child] of style.children.entries()) {
    const [tag, val] = expected[i]
    if (!isElement(child, tag) || child.children.length || attributes(child).length !== (val === undefined ? 0 : 1) ||
      attribute(child, 'val') !== val || !/^[ \t\r\n]*$/.test(part.source.slice(cursor, child.start)) ||
      !/^(?:[ \t\r\n]*<\/[^>]+>)?$/.test(part.source.slice(child.openEnd, child.end))) return false
    cursor = child.end
  }
  return /^[ \t\r\n]*<\/[^>]+>$/.test(part.source.slice(cursor, style.end))
}

// These are the pinned writer's functional styles, including its custom
// helpers. FirstParagraph has its own explicit shared-style policy.
const functionalId = /^(?:Normal|BodyText(?:Char)?|Compact|Title(?:Char)?|Subtitle(?:Char)?|Author|Date|Abstract(?:Title)?|Bibliography|Heading[1-9](?:Char)?|BlockText|Footnote(?:Text|BlockText|Reference)|Endnote(?:Text|Reference)|DefaultParagraphFont|Table|Definition(?:Term)?|Caption|TableCaption|ImageCaption|Figure|CaptionedFigure|VerbatimChar|SectionNumber|Hyperlink|TOCHeading)$/

// Conventional Word text-style IDs. Keep known native IDs protected even
// if a template gives one a historical technical primary or a custom flag.
const wordTextIds = new Set((
  'BookTitle Closing CommentReference CommentText CommentSubject BalloonText EndnoteText EndnoteReference ' +
  'EnvelopeAddress EnvelopeReturn FollowedHyperlink Footer Header Emphasis Strong IntenseEmphasis ' +
  'IntenseQuote IntenseReference SubtleEmphasis SubtleReference Quote NoSpacing ListParagraph ' +
  'IndexHeading LineNumber MacroText MessageHeader DocumentMap NormalIndent NormalWeb NoteHeading ' +
  'PageNumber PlainText Salutation Signature TableofAuthorities TableofFigures TOAHeading'
).split(' '))
function knownNativeId(id: string) {
  const base = id.endsWith('Char') ? id.slice(0, -4) : id
  return functionalId.test(id) || functionalId.test(base) || wordTextIds.has(base) ||
    /^(?:Index|TOC)[1-9]$/.test(base) || /^List(?:Bullet|Continue|Number)?[2-5]?$/.test(base) ||
    /^BodyText(?:FirstIndent|Indent)?[2-3]?$/.test(base) ||
    /^HTML(?:Acronym|Address|Cite|Code|Definition|Keyboard|Preformatted|Sample|Typewriter|Variable)$/.test(base)
}

function indexStyles(part: XmlPart, owner?: RuntimeLease, visit?: (definition: Definition, name: XmlElement | undefined) => void, retainFormatting = false): Index {
  if (!isElement(part.root, 'styles')) throw invalidDocx('Invalid Word styles root', part.path)
  const ids = new Map<string, Definition>(), names = new Map<string, Definition | null>()
  for (const style of part.root.children) {
    if (!isElement(style, 'style')) continue
    const id = attribute(style, 'styleId'), declaredFamily = attribute(style, 'type')
    const family = declaredFamily ?? 'paragraph'
    const nameNodes = style.children.filter(child => isElement(child, 'name'))
    const primary = attribute(nameNodes[0], 'val')
    if (id === '' || !family || nameNodes.length > 1 || (nameNodes.length && primary === undefined)) throw invalidDocx('Invalid Word style definition or primary name: ' + id, part.path)
    if (id !== undefined && ids.has(id)) throw invalidDocx('Duplicate Word style ID: ' + id, part.path)
    owner?.grow('Word style identities', 384 + 4 * ((id?.length ?? 0) + family.length + (primary?.length ?? 0)))
    const definition: Definition = {
      id, aliases: [], family, defaultedFamily: declaredFamily === undefined, primary, stockFirst: id === 'FirstParagraph' && stockFirst(style, part),
      custom: ['true', '1', 'on'].includes(attribute(style, 'customStyle') ?? ''),
      native: (id !== undefined && knownNativeId(id)) || ['true', '1', 'on'].includes(attribute(style, 'default') ?? '') ||
        ['false', '0', 'off'].includes(attribute(style, 'customStyle') ?? ''),
      formatting: id && retainFormatting ? styleFormatting(style, owner) : undefined
    }
    if (id !== undefined) ids.set(id, definition)
    const register = (name: string) => {
      // NFKC and case conversion can expand a single Unicode scalar.
      owner?.grow('Word normalized name index', 160 + 64 * name.length)
      const key = displayKey(name)
      if (key) names.set(key, !names.has(key) || names.get(key) === definition ? definition : null)
    }
    if (primary) register(primary)
    for (const aliases of style.children.filter(child => isElement(child, 'aliases'))) {
      const values = attribute(aliases, 'val') ?? ''
      owner?.grow('Word aliases', 64 + 32 * values.length)
      definition.aliases.push(values)
      for (const value of values.split(',')) register(value)
    }
    visit?.(definition, nameNodes[0])
  }
  return { ids, names }
}

export function readReferenceStyles(part: XmlPart, refs: DocxReference, owner?: RuntimeLease) {
  if (part.path === effectsPath) { refs.effects = indexStyles(part, owner, undefined, true); return }
  refs.styles = indexStyles(part, owner, ({ family, primary, id }) => {
    if (primary && family === 'paragraph') {
      if (primary === 'Footnote Text' && refs.paragraphs.has(primary)) throw invalidDocx('Ambiguous native note paragraph style', part.path)
      owner?.grow('DOCX reference paragraph style name', 128)
      refs.paragraphs.set(primary, id ?? null)
    } else if (family === 'character' && primary === 'Footnote Reference') {
      if (refs.marker !== undefined) throw invalidDocx('Ambiguous native note marker style', part.path)
      refs.marker = id ?? null
    }
  }, true)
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

interface Binding extends ResolvedWordStyle {
  writerName: string
  stockFirst: boolean
  fromReference: boolean
  body: boolean
  note: boolean
  seenBody: boolean
  seenNote: boolean
  defined: boolean
}
function available(index: Index | undefined, name: string, id: string, path: string) {
  const owner = index?.names.get(displayKey(name))
  if (owner !== undefined && owner?.id !== id)
    throw invalidDocx('Word style name or alias collision for ' + name + ' (' + id + ', ' + (owner ? owner.id ?? 'style without a stable ID' : 'multiple definitions') + ')', path)
}
function checkWordLengths(name: string, id: string, def: Definition | undefined, path: string) {
  if (id.length > wordStyleLimit) throw invalidDocx(idLengthMessage, path)
  const aliases = def?.aliases.reduce((sum, value) => sum + (value ? 1 + value.length : 0), 0) ?? 0
  if (name.length + aliases > wordStyleLimit) throw invalidDocx(nameLengthMessage, path)
}
function checkEffects(index: Index | undefined, binding: Binding) {
  if (!index) return
  const alt = index.ids.get(binding.styleId)
  if (alt && (alt.family !== binding.family || alt.primary !== binding.writerName || (binding.stockFirst && !alt.stockFirst)))
    throw invalidDocx('Contradictory stylesWithEffects definition for ' + binding.styleId, effectsPath)
  if (alt) checkWordLengths(binding.name, binding.styleId, alt, effectsPath)
  available(index, binding.writerName, binding.styleId, effectsPath)
  available(index, binding.name, binding.styleId, effectsPath)
}

export class WordStylePlan {
  private readonly byTuple = new Map<string, Binding>()
  readonly byId = new Map<string, Binding>()
  private readonly byName = new Map<string, string>()
  constructor(private readonly options?: ReadonlyMap<string, WordStyleName>, private readonly reference?: DocxReference, private readonly owner?: RuntimeLease) { }

  writerName(family: StyleFamily, roles: readonly string[], technical: string, note: boolean) {
    const prior = this.byTuple.get(technical)
    if (prior) {
      if (note && family === 'paragraph' && !prior.fromReference) return
      if (note) prior.note = true
      else prior.body = true
      return prior.writerName
    }
    const row = this.options?.get(roleKey(family, roles))
    const name = row?.name ?? defaultPrimary.get(technical) ?? technical
    const required = row?.referenceStyleId
    const index = this.reference?.styles
    let def: Definition | undefined
    if (required) {
      if (!this.reference) throw failure('invalid_contract', 'pandoc.resources', 'Word style ' + required + ' requires a reference document', stylesPath)
      def = index?.ids.get(required)
      if (!def) throw invalidDocx('Missing required reference style ID: ' + required, stylesPath)
    } else {
      def = index?.ids.get(technical)
      const legacy = index?.names.get(displayKey(technical))
      if (legacy === null) throw invalidDocx('Ambiguous reference primary or alias for ' + technical, stylesPath)
      if (legacy?.primary === technical) {
        if (!legacy.id) throw invalidDocx('Reference style requires a stable Word style ID: ' + technical, stylesPath)
        if (def && def !== legacy) throw invalidDocx('Conflicting reference IDs for ' + technical + ': ' + def.id + ', ' + legacy.id, stylesPath)
        def = legacy
      }
    }
    if (def && !validWordPrimary(def.primary))
      throw invalidDocx('Reference style ' + def.id + ' requires a usable primary name', stylesPath)
    if (def && def.family !== family) throw invalidDocx('Wrong reference style family for ' + def.id, stylesPath)
    // A note-only paragraph is native unless the template intentionally binds
    // this tuple. A stock helper in a supplied template is still implicit.
    const fromReference = !!def
    if (note && family === 'paragraph' && !fromReference) return
    const helper = index?.ids.get('FirstParagraph')
    const shared = !def && technical === 'IDML-P-first-paragraph' && name === 'First Paragraph' && (!this.reference || !!helper)
    if (shared) def = helper
    if (def?.id === 'FirstParagraph' && !def.stockFirst && required !== def.id)
      throw invalidDocx('Customized FirstParagraph requires explicit referenceStyleId', stylesPath)
    const styleId = def?.id ?? (shared ? 'FirstParagraph' : technical)
    const writerName = def?.primary ?? (shared ? 'First Paragraph' : technical)
    if (def?.id === 'FirstParagraph' && name !== def.primary)
      throw invalidDocx('Shared FirstParagraph must keep its primary name ' + def.primary + '; select an independent style for ' + name, stylesPath)
    if (def && name !== def.primary && (def.native || this.reference?.marker === def.id ||
      this.reference?.paragraphs.get('Footnote Text') === def.id))
      throw invalidDocx('Cannot rename a native Word style: ' + def.id, stylesPath)
    if (def && name !== def.primary && !def.custom && def.id !== technical && def.primary !== technical)
      throw invalidDocx('Ambiguous Word style identity for rename: ' + def.id, stylesPath)
    this.owner?.grow('Word active role binding and normalized keys', 640 + 80 * (name.length + writerName.length + styleId.length))
    checkWordLengths(name, styleId, def, stylesPath)
    const key = displayKey(name)
    const reserved = reservedWordFamily(key)
    if (reserved && reserved !== family) throw invalidDocx('Word primary name ' + name + ' is reserved for the ' + reserved + ' family', stylesPath)
    available(index, name, styleId, stylesPath)
    available(index, writerName, styleId, stylesPath)
    if (this.byId.has(styleId)) throw invalidDocx('Multiple tuples bind Word style ' + styleId, stylesPath)
    const previous = this.byName.get(key)
    if (previous) throw invalidDocx('Requested Word style name collision for ' + name + ' (' + previous + ', ' + styleId + ')', stylesPath)
    const binding = {
      family, roles: [...roles], name, styleId, writerName, stockFirst: shared, fromReference,
      body: !note, note, seenBody: false, seenNote: false, defined: false,
    }
    checkEffects(this.reference?.effects, binding)
    this.byName.set(key, styleId)
    this.byId.set(styleId, binding)
    this.byTuple.set(technical, binding)
    return writerName
  }

  inspectFinal(part: XmlPart) {
    if (part.path === stylesPath) {
      for (const style of part.root.children) {
        if (!isElement(style, 'style')) continue
        const binding = this.byId.get(attribute(style, 'styleId') ?? '')
        if (!binding) continue
        const primary = attribute(style.children.find(child => isElement(child, 'name')), 'val')
        if (binding.defined || (attribute(style, 'type') ?? 'paragraph') !== binding.family || primary !== binding.name)
          throw invalidDocx('Changed final Word style definition for ' + binding.styleId, part.path)
        binding.defined = true
      }
      return
    }
    const note = part.path === 'word/footnotes.xml'
    for (const node of part.elements) {
      const paragraph = isElement(node, 'pStyle')
      if (!paragraph && !isElement(node, 'rStyle')) continue
      const binding = this.byId.get(attribute(node, 'val') ?? '')
      if (!binding || !isElement(node.parent, paragraph ? 'pPr' : 'rPr') || !isElement(node.parent?.parent, paragraph ? 'p' : 'r')) continue
      if (binding.family !== (paragraph ? 'paragraph' : 'character')) throw invalidDocx('Wrong family for Word style use: ' + binding.styleId, part.path)
      if (note) binding.seenNote = true
      else binding.seenBody = true
    }
  }

  verify() {
    for (const binding of this.byId.values()) {
      if (!binding.defined) throw invalidDocx('Missing final Word style definition for ' + binding.styleId, stylesPath)
      if (binding.body && !binding.seenBody) throw invalidDocx('Missing body use for Word style ' + binding.styleId, 'word/document.xml')
      if (binding.note && !binding.seenNote) throw invalidDocx('Missing note use for Word style ' + binding.styleId, 'word/footnotes.xml')
    }
  }

  verifyFormatting(id: string, aliases: readonly string[], style: XmlElement, path: string, scratch?: RuntimeLease) {
    const original = (path === effectsPath ? this.reference?.effects : this.reference?.styles)?.ids.get(id)
    if (original && (original.aliases.length !== aliases.length || original.aliases.some((value, i) => value !== aliases[i])))
      throw invalidDocx('Writer changed reference aliases for ' + id, path)
    if (original?.formatting && !sameFormatting(original.formatting, styleFormatting(style, scratch)))
      throw invalidDocx('Writer changed reference formatting or style links for ' + id, path)
  }

  expectsEffects(id: string) {
    return this.reference?.effects?.ids.has(id)
  }

  receipt(): WordStyleReceipt {
    const styles = Array.from(this.byId.values(), ({ family, roles, name, styleId }) => ({ family, roles, name, styleId }))
    return { policy: 'word-primary-names-v1', styles }
  }
}

// Edit the value token alone. Namespace declarations and unrelated attributes
// (including an extension's own val attribute) keep their original spelling.
function rename(part: XmlPart, node: XmlElement, name: string): XmlEdit {
  const target = attributes(node).find(a => a.uri === word && a.local === 'val')!
  const startTag = part.source.slice(node.start, node.openEnd)
  const values = /[ \t\r\n]+([^\s=/>]+)\s*=\s*(["'])([\s\S]*?)\2/g
  for (const match of startTag.matchAll(values)) if (match[1] === target.name) {
    const end = node.start + match.index + match[0].length - 1
    const value = name.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;').replace(/'/g, '&apos;')
      .replace(/\t/g, '&#9;').replace(/\n/g, '&#10;').replace(/\r/g, '&#13;')
    return { start: end - match[3].length, end, value }
  }
  throw invalidDocx('Missing qualified primary name attribute', part.path)
}

export async function finalizeWordStyles(parts: DocxParts, plan: WordStylePlan) {
  let types: ReturnType<typeof stylePartTypes> | undefined
  if (parts.has('[Content_Types].xml')) await parts.xml('[Content_Types].xml', (part, scratch) => {
    types = stylePartTypes(readContentTypes(part, scratch), parts.paths())
  })
  for (const path of [rootRelationships, mainRelationships]) {
    if (parts.has(path)) await parts.xml(path, (part, scratch) => checkStyleRelationships(part, parts.has, types, scratch))
  }
  for (const path of [stylesPath, effectsPath]) {
    const effects = path === effectsPath
    if (!parts.has(path)) {
      if (!effects && plan.byId.size) throw invalidDocx('Missing writer style definitions', path)
      for (const id of plan.byId.keys()) {
        if (plan.expectsEffects(id)) throw invalidDocx('Missing writer stylesWithEffects part for ' + id, path)
      }
      continue
    }
    await parts.xml(path, (part, scratch) => {
      const edits: XmlEdit[] = []
      const index = indexStyles(part, scratch, (def, node) => {
        if (!def.id) return
        const binding = plan.byId.get(def.id)
        if (!binding) return
        if (!node || !validWordPrimary(def.primary))
          throw invalidDocx('Writer style ' + def.id + ' requires a usable primary name', path)
        if (def.family !== binding.family || def.primary !== binding.writerName || (binding.stockFirst && !def.stockFirst))
          throw invalidDocx('Contradictory writer ' + (effects ? 'stylesWithEffects' : 'style') + ' definition for ' + def.id, path)
        checkWordLengths(binding.name, def.id, def, path)
        plan.verifyFormatting(def.id, def.aliases, node.parent!, path, scratch)
        if (def.primary !== binding.name) {
          if (def.native) throw invalidDocx('Cannot rename a native Word style: ' + def.id, path)
          scratch?.grow('Word style primary edit', 128 + 16 * binding.name.length)
          edits.push(rename(part, node, binding.name))
        }
      })
      for (const binding of plan.byId.values()) {
        if (effects && plan.expectsEffects(binding.styleId) && !index.ids.has(binding.styleId))
          throw invalidDocx('Missing writer stylesWithEffects definition for ' + binding.styleId, path)
        const named = index.names.get(displayKey(binding.writerName))
        if (named && !named.id && named.primary === binding.writerName)
          throw invalidDocx('Writer style requires a stable Word style ID: ' + binding.writerName, path)
        if (!effects && !index.ids.has(binding.styleId)) throw invalidDocx('Missing writer style definition for ' + binding.styleId, path)
        available(index, binding.name, binding.styleId, path)
        available(index, binding.writerName, binding.styleId, path)
      }
      return edits.length ? applyXmlEdits(part, edits, scratch) : undefined
    })
  }
}
