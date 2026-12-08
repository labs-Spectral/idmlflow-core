import { effectiveBudget, measureJson, snapshotJson, type JsonCharge } from './budget.js'
import { classified, failure } from './error.js'
import type { PandocAstBudget, PandocDocument } from './types.js'

// Constructor payloads follow Text.Pandoc.Definition in pandoc-types 1.23.1.1.
// Validate the JSON shape before the writer applies its own resource policy.
type Check = (value: unknown) => boolean
const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const text: Check = v => typeof v === 'string'
const integer: Check = v => typeof v === 'number' && Number.isInteger(v) && v >= -2147483648 && v <= 2147483647
const list = (item: Check): Check => v => Array.isArray(v) && Array.prototype.every.call(v, item)
const tuple = (...items: Check[]): Check => v => Array.isArray(v) && v.length === items.length && items.every((check, i) => check(v[i]))
const enumerable = (v: object, key: string) => Object.prototype.propertyIsEnumerable.call(v, key)
const object = (fields: Record<string, Check>): Check => v => record(v) &&
  Object.keys(v).length === Object.keys(fields).length && Object.entries(fields).every(([key, check]) => enumerable(v, key) && check(v[key]))
const map = (item: Check): Check => v => record(v) && Object.values(v).every(item)
function variant(v: unknown, constructors: Record<string, Check | null>): boolean {
  if (!record(v) || !enumerable(v, 't') || typeof v.t !== 'string' || !Object.hasOwn(constructors, v.t)) return false
  const payload = constructors[v.t]
  return payload === null ? Object.keys(v).length === 1 :
    Object.keys(v).length === 2 && enumerable(v, 'c') && payload(v.c)
}
function enumeration(...tags: string[]): Check {
  const constructors = Object.fromEntries(tags.map(tag => [tag, null]))
  return v => variant(v, constructors)
}
const attr = tuple(text, list(text), list(tuple(text, text)))
const target = tuple(text, text)
const blocks = list(v => variant(v, block))
const inlines = list(v => variant(v, inline))
const metaValue: Check = v => variant(v, metadata)
const metadata: Record<string, Check> = { MetaBool: v => typeof v === 'boolean', MetaString: text, MetaMap: map(metaValue),
  MetaList: list(metaValue), MetaInlines: inlines, MetaBlocks: blocks }
const alignment = enumeration('AlignLeft', 'AlignRight', 'AlignCenter', 'AlignDefault')
const width: Check = v => variant(v, { ColWidthDefault: null, ColWidth: n => typeof n === 'number' && Number.isFinite(n) })
const caption = tuple(v => v === null || inlines(v), blocks)
const cell = tuple(attr, alignment, integer, integer, blocks)
const rows = list(tuple(attr, list(cell)))
const tableEnd = tuple(attr, rows)
const tableBody = tuple(attr, integer, rows, rows)
const listStyle = enumeration('DefaultStyle', 'Example', 'Decimal', 'LowerRoman', 'UpperRoman', 'LowerAlpha', 'UpperAlpha')
const listDelimiter = enumeration('DefaultDelim', 'Period', 'OneParen', 'TwoParens')
const block: Record<string, Check | null> = {
  Plain: inlines, Para: inlines, LineBlock: list(inlines), CodeBlock: tuple(attr, text), RawBlock: target,
  BlockQuote: blocks, OrderedList: tuple(tuple(integer, listStyle, listDelimiter), list(blocks)), BulletList: list(blocks),
  DefinitionList: list(tuple(inlines, list(blocks))), Header: tuple(integer, attr, inlines), HorizontalRule: null,
  Table: tuple(attr, caption, list(tuple(alignment, width)), tableEnd, list(tableBody), tableEnd),
  Figure: tuple(attr, caption, blocks), Div: tuple(attr, blocks),
}
const citation = object({ citationId: text, citationPrefix: inlines, citationSuffix: inlines,
  citationMode: enumeration('AuthorInText', 'SuppressAuthor', 'NormalCitation'), citationNoteNum: integer, citationHash: integer })
const inline: Record<string, Check | null> = {
  Str: text, Emph: inlines, Underline: inlines, Strong: inlines, Strikeout: inlines, Superscript: inlines,
  Subscript: inlines, SmallCaps: inlines, Quoted: tuple(enumeration('SingleQuote', 'DoubleQuote'), inlines),
  Cite: tuple(list(citation), inlines), Code: tuple(attr, text), Space: null, SoftBreak: null, LineBreak: null,
  Math: tuple(enumeration('InlineMath', 'DisplayMath'), text), RawInline: target, Link: tuple(attr, inlines, target),
  Image: tuple(attr, inlines, target), Note: blocks, Span: tuple(attr, inlines),
}
const version = tuple(...[1, 23, 1, 1].map(part => (v: unknown) => v === part))
function checkGrammar(ast: unknown): asserts ast is PandocDocument {
  if (!record(ast) || !Object.hasOwn(ast, 'pandoc-api-version')) throw failure('invalid_contract', 'pandoc.validate', 'Expected a versioned Pandoc document')
  if (!version(ast['pandoc-api-version'])) {
    throw failure('incompatible_version', 'pandoc.validate', 'Expected Pandoc API version 1.23.1.1')
  }
  if (!object({ 'pandoc-api-version': version, blocks, meta: map(metaValue) })(ast)) {
    throw failure('invalid_contract', 'pandoc.validate', 'Invalid Pandoc AST grammar')
  }
}
export function snapshotPandocAst(ast: unknown, budget: PandocAstBudget, charge?: JsonCharge) {
  try {
    const { snapshot, bytes } = snapshotJson(ast, effectiveBudget(budget), charge)
    checkGrammar(snapshot)
    return { document: snapshot, bytes }
  } catch (error) { throw classified(error, 'invalid_contract', 'pandoc.validate') }
}
export function validatePandocAst(ast: unknown, budget: PandocAstBudget): asserts ast is PandocDocument {
  snapshotPandocAst(ast, budget)
}

/** Only for JSON parsed or captured by this SDK. Public inputs must still be snapshotted. */
export function validateOwnedPandocAst(ast: unknown, budget: PandocAstBudget): asserts ast is PandocDocument {
  measureJson(ast, effectiveBudget(budget), () => {})
  checkGrammar(ast)
}
