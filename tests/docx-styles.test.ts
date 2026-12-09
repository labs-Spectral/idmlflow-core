import { expect, test } from 'vitest'
import { writeProjection, type ProjectionOptions } from '../src/projection.js'
import type { PandocAstPort } from '../src/pandoc/port.js'
import { word } from '../src/docx/xml.js'
import { createRuntimeBudget } from '../src/runtime-accounting.js'
import { zip } from './fixtures/assembly.js'
import { budget } from './fixtures/projection-book.js'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'

const enc = new TextEncoder()
const p = 'paragraph', c = 'character'
const div = (roles: string[]) => ({ t: 'Div', c: [['', roles, []], [{ t: 'Para', c: [{ t: 'Str', c: 'text' }] }]] })
const definition = (id: string, name = id, family = p, extra = '') =>
  '<x:style x:type="' + family + '" x:styleId="' + id + '"><x:name foreign:val="unchanged" x:val=\'' + name + '\'/>' + extra + '</x:style>'
const custom = (definition: string) => definition.replace('<x:style ', '<x:style x:customStyle="1" ')
const technical = 'IDML-P-epigraph'
function packageBytes(defs: string, uses = '<x:p><x:pPr><x:pStyle x:val="' + technical + '"/></x:pPr></x:p>', effects?: string, extra: string[][] = [], declarations = '') {
  const styles = (s: string) => '<x:styles xmlns:x="' + word + '" xmlns:foreign="urn:extra">' + s + '</x:styles>'
  return zip([
    ['[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>' + declarations + '</Types>'],
    ['word/document.xml', '<x:document xmlns:x="' + word + '"><x:body>' + uses + '</x:body></x:document>'],
    ['word/styles.xml', styles(defs)], ...(effects === undefined ? [] : [['word/stylesWithEffects.xml', styles(effects)]]), ...extra
  ].map(([name, xml]) => [name, enc.encode(xml)]))
}
const entry = (roles: string[], name: string, referenceStyleId?: string) => ({ family: p, roles, name, ...(referenceStyleId ? { referenceStyleId } : {}) })
function run({ options = {}, reference, defs = definition(technical), effects, uses, roles = [['epigraph']], format = 'docx', observe, output }:
  { options?: object; output?: Uint8Array; reference?: Uint8Array; defs?: string; effects?: string; uses?: string; roles?: string[][]; format?: 'docx' | 'markdown'; observe?: (ast: unknown, reference?: Uint8Array, filename?: string) => void } = {}) {
  const projection = { ast: { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: roles.map(div) }, resources: [], capabilities: [], receipt: { paragraphs: [], target: { format, metadata: {} } } }
  const port = {
    async exportAst(ast: unknown, _format: string, options: { referenceDoc?: { bytes: Uint8Array; filename: string } }) {
      observe?.(ast, options.referenceDoc?.bytes, options.referenceDoc?.filename); return {
        bytes: output ?? packageBytes(defs, uses, effects), runtimeVersion: '3.9',
        mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document', stderr: ''
      }
    }
  } as unknown as PandocAstPort
  return writeProjection({ format }, port, { read: () => { throw Error() } }, { budget, ...options, ...(reference && { referenceDoc: { filename: 'house.docx', bytes: reference } }) } as ProjectionOptions,
    async () => ({ projection, generation: 1, versions: {}, diagnostics: [] }) as never)
}
const readStyles = (bytes: Uint8Array, path = 'word/styles.xml') => execFileSync('python3', ['-c',
  'import io,sys,zipfile;sys.stdout.buffer.write(zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read())).read(sys.argv[1]))', path], { input: bytes, encoding: 'utf8' })
test('default primary replaces only the namespaced value in the original style definition', async () => {
  const defs = definition(technical, technical, p, '<foreign:ext foreign:key="x"/>')
  const out = await run({ defs, effects: defs })
  for (const path of ['word/styles.xml', 'word/stylesWithEffects.xml'])
    expect(readStyles(out.bytes, path)).toContain(defs.replace("x:val='" + technical + "'", "x:val='Epigraph'"))
})
test('captures ordered tuple overrides and reference bytes before yielding; unused requirements have no effect', async () => {
  const first = entry(['one', 'two'], 'A & B', 'House')
  const defs = custom(definition('House', 'Existing')) + definition('IDML-P-two+one')
  const reference = packageBytes(defs)
  const result = run({
    options: { wordStyleNames: [first, entry(['absent'], 'Unused', 'Missing')] }, reference, defs,
    roles: [['one', 'two'], ['two', 'one']], uses: ['House', 'IDML-P-two+one'].map(id => '<x:p><x:pPr><x:pStyle x:val="' + id + '"/></x:pPr></x:p>').join(''),
    observe: ast => expect(JSON.stringify(ast)).toContain('["custom-style","Existing"]')
  })
  first.roles.reverse(); first.name = 'MUTATED'; reference.fill(0)
  const xml = readStyles((await result).bytes)
  expect(xml).toContain("x:val='A &amp; B'")
  expect(xml).toContain("x:val='IDML-P-two+one'")
  expect(xml).not.toContain('Unused')
})
test.each([
  ['required reference', { options: { wordStyleNames: [entry(['epigraph'], 'X', 'House')] } }, /requires.*reference document/i],
  ['missing explicit ID', { reference: packageBytes(''), options: { wordStyleNames: [entry(['epigraph'], 'X', 'House')] } }, /missing.*House/i],
  ['wrong family', { reference: packageBytes(definition(technical, technical, c)) }, /family/i],
  ['contradictory implicit IDs', { reference: packageBytes(definition('House', technical) + definition(technical, 'Other')) }, /conflict/i],
  ['duplicate IDs across families', { defs: definition(technical) + definition(technical, 'Different', c) }, /duplicate.*ID/i],
  ['reference name-only match', { reference: packageBytes(definition('Foreign', 'Epigraph')) }, /collision/i],
  ['normalized alias across families', { defs: definition(technical) + definition('Other', 'Name', c, '<x:aliases x:val="Other, ＥＰＩＧＲＡＰＨ "/>') }, /collision/i],
  ['missing definition', { defs: '' }, /missing.*definition/i],
  ['missing use', { uses: '' }, /missing.*use/i],
  ['missing reference effects definition in writer output', { reference: packageBytes(definition(technical), undefined, definition(technical)) }, /missing.*stylesWithEffects/i],
  ['reference effects disagrees on style identity', { reference: packageBytes(definition(technical), undefined, definition(technical, 'Other')) }, /contradictory.*stylesWithEffects/i],
  ['built-in cannot be renamed', { reference: packageBytes(definition('BodyText', 'Body Text')), options: { wordStyleNames: [entry(['epigraph'], 'X', 'BodyText')] } }, /native/i],
  ['foreign normalized name cannot claim stock helper', { roles: [['other']], defs: definition('IDML-P-other') + definition('FirstParagraph', 'First Paragraph'), options: { wordStyleNames: [entry(['other'], 'Ｆｉｒｓｔ　Ｐａｒａｇｒａｐｈ')] } }, /collision/i],
  ['independent template collides with stock helper', { roles: [['first-paragraph']], reference: packageBytes(definition('House', 'IDML-P-first-paragraph') + definition('FirstParagraph', 'First Paragraph')) }, /collision.*First Paragraph.*House.*FirstParagraph/i],
  ['writer changed bound formatting', { reference: packageBytes(definition(technical, technical, p, '<x:basedOn x:val="BodyText"/><x:pPr><x:ind x:left="25"/></x:pPr>')), defs: definition(technical, technical, p, '<x:basedOn x:val="BodyText"/><x:pPr><x:ind x:left="5"/></x:pPr>') }, /changed.*formatting/i],
  ['normalized whitespace alias', { options: { wordStyleNames: [entry(['epigraph'], 'Two Names')] }, defs: definition(technical) + definition('Foreign', 'foreign', c, '<x:aliases x:val="Two&#133;Names"/>') }, /collision/i],
  ['different effects name', { effects: definition(technical, 'Inconsistent') }, /effects|contradict/i],
  ['two tuples bind same style', { roles: [['epigraph'], ['other']], reference: packageBytes(custom(definition('House', 'Reference'))), options: { wordStyleNames: [entry(['epigraph'], 'A', 'House'), entry(['other'], 'B', 'House')] } }, /multiple tuples|already bound/i],
] as const)('%s is a specific failure with an offending part', async (_name, spec, reason) => {
  await expect(run(spec as Parameters<typeof run>[0])).rejects.toMatchObject({ diagnostic: { message: expect.stringMatching(reason), part: expect.any(String) } })
})
test.each([
  ['non-DOCX', [], 'markdown'], ['non-array', {}, 'docx'], ['empty roles', [entry([], 'no')], 'docx'], ['unknown field', [{ ...entry(['x'], 'X'), typo: true }], 'docx'],
  ['illegal XML', [entry(['x'], 'bad\u0001')], 'docx'], ['empty primary', [entry(['x'], '  ')], 'docx'], ['duplicate tuple', [entry(['x'], 'A'), entry(['x'], 'B')], 'docx'],
] as const)('%s option fails before the writer', async (_label, wordStyleNames, format) => {
  await expect(run({ format, options: { wordStyleNames } })).rejects.toMatchObject({ diagnostic: { code: expect.stringMatching(/invalid_contract|unsupported_rule/), message: expect.stringMatching(/Word|DOCX/i) } })
})
test('over-budget options and cancellation release the operation leases', async () => {
  const accounting = createRuntimeBudget(4_000_000)
  await expect(run({ options: { accounting, budget: { ...budget, maxInputBytes: 500 }, wordStyleNames: [entry(['epigraph'], 'x'.repeat(600))] } })).rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded' } })
  const controller = new AbortController()
  await expect(run({ options: { accounting, signal: controller.signal }, observe: () => controller.abort() })).rejects.toMatchObject({ name: 'AbortError' })
  expect(accounting.ownedBytes).toBe(0)
})

test('a reference without FirstParagraph uses an independent technical definition', async () => {
  const id = 'IDML-P-first-paragraph'
  const out = await run({
    roles: [['first-paragraph']], reference: packageBytes(''), defs: definition(id),
    uses: '<x:p><x:pPr><x:pStyle x:val="' + id + '"/></x:pPr></x:p>',
    observe: ast => expect(JSON.stringify(ast)).toContain('["custom-style","IDML-P-first-paragraph"]')
  })
  expect(readStyles(out.bytes)).toContain("x:val='First Paragraph'")
})

test('repeated uses do not retain another copy of the role or use identity', async () => {
  const { WordStylePlan } = await import('../src/docx/styles.js')
  const { parseXml } = await import('../src/docx/xml.js')
  const ledger = createRuntimeBudget(1_000_000)
  const owner = ledger.reserve({})
  try {
    const plan = new WordStylePlan(undefined, undefined, owner)
    plan.writerName('paragraph', ['epigraph'], technical, false)
    const admitted = ledger.ownedBytes
    for (let i = 0; i < 100; i++) plan.writerName('paragraph', ['epigraph'], technical, false)
    const use = '<w:p><w:pPr><w:pStyle w:val="' + technical + '"/></w:pPr></w:p>'
    plan.inspectFinal(parseXml('word/document.xml', enc.encode('<w:document xmlns:w="' + word + '">' + use.repeat(80) + '</w:document>'), budget))
    expect(ledger.ownedBytes).toBe(admitted)
  } finally { owner.release() }
  expect(ledger.ownedBytes).toBe(0)
})

test('reference style depth exhaustion retains the limit diagnostic and part', async () => {
  const { verifyReference } = await import('../src/projection-files.js')
  const nested = '<x:pPr>' + '<x:ext>'.repeat(14) + '</x:ext>'.repeat(14) + '</x:pPr>'
  const reference = packageBytes(definition(technical, technical, p, nested))
  await expect(verifyReference(reference, 'docx', { ...budget, maxDepth: 8 }, new AbortController().signal, 'house.docx'))
    .rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded', part: 'word/styles.xml' } })
})

const unnamed = '<x:style x:type="paragraph" x:styleId="HouseQuote"><x:basedOn x:val="Normal"/></x:style>'

test('unrelated unnamed template style survives alongside active bindings', async () => {
  const defs = definition(technical) + unnamed
  const out = await run({ reference: packageBytes(defs), defs })
  expect(readStyles(out.bytes)).toContain(unnamed)
})

test.each([
  ['duplicate ID', unnamed + definition('HouseQuote', 'Other', c), /duplicate.*ID/i],
  ['alias collision', unnamed.replace('</x:style>', '<x:aliases x:val="epigraph"/></x:style>'), /collision/i],
])('unnamed definitions still participate in %s checks', async (_label, other, expected) => {
  await expect(run({ defs: definition(technical) + other })).rejects.toThrow(expected as RegExp)
})

test('an explicit active unnamed binding requires a usable Word primary', async () => {
  await expect(run({ reference: packageBytes(unnamed), options: { wordStyleNames: [entry(['epigraph'], 'Epigraph', 'HouseQuote')] } }))
    .rejects.toThrow(/HouseQuote.*usable primary/i)
})

test.each(['ListParagraph', 'TOC3', 'ListBullet4', 'IntenseEmphasis'])('the unflagged Word built-in %s keeps its primary', async id => {
  const family = id === 'IntenseEmphasis' ? c : p
  const defs = definition(id, 'Existing primary', family)
  const row = { ...entry(['epigraph'], 'Opening Quote', id), family }
  if (family === c) {
    const { WordStylePlan, readReferenceStyles } = await import('../src/docx/styles.js')
    const { parseXml } = await import('../src/docx/xml.js')
    const ref = { paragraphs: new Map<string, string>(), bookmarks: new Set<string>() }
    readReferenceStyles(parseXml('word/styles.xml', enc.encode('<x:styles xmlns:x="' + word + '" xmlns:foreign="urn:extra">' + defs + '</x:styles>'), budget), ref)
    const plan = new WordStylePlan(new Map([['["character","epigraph"]', { ...row, family: 'character' }]]), ref)
    expect(() => plan.writerName('character', ['epigraph'], 'IDML-C-epigraph', false)).toThrow(/native|built-in/i)
  } else {
    await expect(run({ reference: packageBytes(defs), options: { wordStyleNames: [row] } })).rejects.toThrow(/native|built-in/i)
  }
})

test.each([false, true])('customized FirstParagraph identified by technical primary requires an explicit ID (note=%s)', async note => {
  const { WordStylePlan, readReferenceStyles } = await import('../src/docx/styles.js')
  const { parseXml } = await import('../src/docx/xml.js')
  const primary = 'IDML-P-first-paragraph'
  const style = definition('FirstParagraph', primary, p, '<x:pPr><x:ind x:left="900"/></x:pPr>')
  const ref = { paragraphs: new Map<string, string>(), bookmarks: new Set<string>() }
  readReferenceStyles(parseXml('word/styles.xml', enc.encode('<x:styles xmlns:x="' + word + '" xmlns:foreign="urn:extra">' + style + '</x:styles>'), budget), ref)
  const row = { family: 'paragraph' as const, roles: ['first-paragraph'], name: primary }
  const key = '["paragraph","first-paragraph"]'
  expect(() => new WordStylePlan(new Map([[key, row]]), ref).writerName('paragraph', row.roles, primary, note)).toThrow(/customized.*explicit/i)
  expect(new WordStylePlan(new Map([[key, { ...row, referenceStyleId: 'FirstParagraph' }]]), ref).writerName('paragraph', row.roles, primary, note)).toBe(primary)
})

test('Word primary names exclude commas even on unused entries', async () => {
  await expect(run({ options: { wordStyleNames: [entry(['unused'], 'Opening, Quotation')] } })).rejects.toThrow(/comma|Word style name/i)
})

const relationshipPart = 'word/_rels/document.xml.rels'
const relRoot = 'http://schemas.openxmlformats.org/package/2006/relationships'
const office = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/'
const effectsRel = 'http://schemas.microsoft.com/office/2007/relationships/stylesWithEffects'
const ordinaryType = 'application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml'
const effectsType = 'application/vnd.ms-word.stylesWithEffects+xml'
const rel = (type: string, target: string, id = 'r1', mode = '') => '<Relationship Id="' + id + '" Type="' + type + '" Target="' + target + '"' + mode + '/>'
const override = (path: string, type: string) => '<Override PartName="/' + path + '" ContentType="' + type + '"/>'
function linked(styles: string, declarations: string, part = relationshipPart) {
  const xml = '<x:styles xmlns:x="' + word + '" xmlns:foreign="urn:extra">' + definition(technical, 'Unexpected') + '</x:styles>'
  return packageBytes(definition(technical), undefined, undefined, [
    [part, '<Relationships xmlns="' + relRoot + '">' + styles + '</Relationships>'],
    ['word/house/effects.xml', xml], ['word/house/styles.xml', xml],
  ], declarations)
}

for (const [label, links, decl, part] of [
  ['relocated effects', rel(effectsRel, 'house/effects.xml'), override('word/house/effects.xml', effectsType)],
  ['relocated styles', rel(office + 'styles', 'house/styles.xml'), override('word/house/styles.xml', ordinaryType)],
  ['external styles', rel(office + 'styles', 'https://example.org/styles.xml', 'r1', ' TargetMode="External"'), ''],
  ['absolute target with surrounding spaces', rel(office + 'styles', ' https://package.invalid/word/styles.xml'), override('word/styles.xml', ordinaryType)],
  ['duplicate links', rel(office + 'styles', 'styles.xml') + rel(office + 'styles', 'styles.xml', 'r2'), override('word/styles.xml', ordinaryType)],
  ['wrong linked type', rel(office + 'styles', 'styles.xml'), override('word/styles.xml', effectsType)],
  ['missing effects target', rel(effectsRel, 'stylesWithEffects.xml'), override('word/stylesWithEffects.xml', effectsType)],
  ['relocated main document', rel(office + 'officeDocument', 'house/doc.xml'), '', '_rels/.rels'],
]) {
  test.each(['reference', 'output'])('%s refuses ' + label + ' with a part diagnostic', async side => {
    const data = linked(links, decl, part)
    await expect(run(side === 'reference' ? { reference: data } : { output: data })).rejects.toMatchObject({
      diagnostic: { message: expect.stringMatching(/style|document.*part/i), part: expect.stringMatching(/\.rels|\[Content_Types\]\.xml/) }
    })
  })
}

test('unflagged foreign template ID and primary have no provenance for a rename', async () => {
  const defs = definition('House', 'Existing')
  const reference = packageBytes(defs)
  const options = { wordStyleNames: [entry(['epigraph'], 'New Name', 'House')] }
  await expect(run({ reference, defs, options })).rejects.toThrow(/ambiguous.*identity/i)
  const unchanged = await run({
    reference, defs, options: { wordStyleNames: [entry(['epigraph'], 'Existing', 'House')] },
    uses: '<x:p><x:pPr><x:pStyle x:val="House"/></x:pPr></x:p>'
  })
  expect(readStyles(unchanged.bytes)).toContain(defs)
})

test('a recognized native ID stays protected under a historical technical primary', async () => {
  const defs = definition('ListParagraph', technical)
  await expect(run({ reference: packageBytes(defs), defs })).rejects.toThrow(/native|built-in/i)
})

test('an injected writer cannot relabel an explicitly native output style', async () => {
  const defs = definition(technical).replace('<x:style ', '<x:style x:customStyle="0" ')
  await expect(run({ defs })).rejects.toThrow(/native|built-in/i)
})

test('canonical linked primary and effects parts are qualified together', async () => {
  const defs = definition(technical)
  const links = rel(office + 'styles', './styles.xml') + rel(effectsRel, '/word/stylesWithEffects.xml', 'r2')
  const raw = packageBytes(defs, undefined, defs, [[relationshipPart, '<Relationships xmlns="' + relRoot + '">' + links + '</Relationships>']],
    override('word/styles.xml', ordinaryType) + override('word/stylesWithEffects.xml', effectsType))
  const result = await run({ output: raw, reference: raw })
  for (const path of ['word/styles.xml', 'word/stylesWithEffects.xml']) expect(readStyles(result.bytes, path)).toContain("x:val='Epigraph'")
})

const withoutId = (style: string) => style.replace(/ x:styleId="[^"]*"/, '')
const withoutType = (style: string) => style.replace(/ x:type="[^"]*"/, '')
const aliases = (value: string) => '<x:aliases x:val="' + value + '"/>'

test('optional style attributes survive reference and final verification in both style parts', async () => {
  const unrelated = withoutId(definition('X', 'Draft')) + withoutType(withoutId(definition('Y', 'Review')))
  const defs = withoutType(definition(technical)) + unrelated
  const out = await run({ reference: packageBytes(defs, undefined, defs), defs, effects: defs })
  for (const path of ['word/styles.xml', 'word/stylesWithEffects.xml']) {
    const xml = readStyles(out.bytes, path)
    expect(xml).toContain(unrelated)
    expect(xml).toContain(withoutType(definition(technical, 'Epigraph')))
  }
})

test.each([
  ['active technical primary', withoutId(definition('X', technical)), /stable.*ID/i],
  ['claimed display primary', withoutId(definition('X', 'Epigraph')), /collision/i],
  ['claimed alias', withoutId(definition('X', 'House', c, aliases('epigraph'))), /collision/i],
  ['global ID with omitted type', withoutType(definition(technical)) + definition(technical, 'Other', c), /duplicate.*ID/i]
] as const)('optional style attributes diagnose %s', async (_label, defs, expected) => {
  await expect(run({ reference: packageBytes(defs) })).rejects.toThrow(expected)
})

test.each([['X'.repeat(254)], ['😀'.repeat(127)]])('capture enforces the 253 UTF-16 unit primary limit', async name => {
  await expect(run({ options: { wordStyleNames: [entry(['unused'], name)] } })).rejects.toMatchObject({
    diagnostic: { phase: 'pandoc.validate', message: expect.stringMatching(/253.*UTF-16/i) }
  })
})

test.each(['reference', 'output', 'reference-effects', 'output-effects'])('final primary and preserved alias separators are bounded in %s', async stage => {
  const name = 'X'.repeat(249), defs = definition(technical), over = definition(technical, technical, p, aliases('a,bc'))
  const options = { wordStyleNames: [entry(['epigraph'], name)] }
  if (stage === 'reference' || stage === 'reference-effects') {
    const effects = stage.endsWith('effects')
    await expect(run({ options, reference: packageBytes(effects ? defs : over, undefined, effects ? over : undefined) }))
      .rejects.toMatchObject({ diagnostic: { part: effects ? 'word/stylesWithEffects.xml' : 'word/styles.xml', message: expect.stringMatching(/aliases.*253/i) } })
  } else {
    const effects = stage.endsWith('effects')
    await expect(run({ options, defs: effects ? defs : over, effects: effects ? over : undefined }))
      .rejects.toMatchObject({ diagnostic: { part: effects ? 'word/stylesWithEffects.xml' : 'word/styles.xml', message: expect.stringMatching(/aliases.*253/i) } })
  }
  const boundary = definition(technical, technical, p, aliases('a,b'))
  const result = await run({ options, defs: boundary, effects: boundary })
  expect(readStyles(result.bytes)).toContain(aliases('a,b'))
})

test('active actual style ID is bounded independently of the role and primary', async () => {
  const role = 'é'.repeat(42)
  const name = 'X'.repeat(253)
  const options = { wordStyleNames: [entry([role], name)] }
  await expect(run({ roles: [[role]], options })).rejects.toThrow(/style ID.*253/i)
  const short = 'S'.repeat(253), defs = custom(definition(short, 'House'))
  const result = await run({ roles: [[role]], options: { wordStyleNames: [entry([role], name, short)] }, defs, reference: packageBytes(defs),
    uses: '<x:p><x:pPr><x:pStyle x:val="' + short + '"/></x:pPr></x:p>' })
  expect(readStyles(result.bytes)).toContain(name)
})

test.each([
  ['paragraph', ' Ｂook　Title ', 'character'], ['character', 'Heading 9', 'paragraph'],
  ['character', 'Medium Grid 3 Accent 6', 'table'], ['paragraph', 'Outline List 2', 'numbering']
] as const)('active %s name %s respects its reserved %s family', async (family, name, reserved) => {
  const { WordStylePlan } = await import('../src/docx/styles.js')
  const row = { family, name, roles: ['epigraph'] }
  const plan = new WordStylePlan(new Map([[JSON.stringify([family, ...row.roles]), row]]))
  expect(() => plan.writerName(family, row.roles, 'IDML-P-epigraph', false)).toThrow(new RegExp('reserved.*' + reserved, 'i'))
})

test('native notes use the effective paragraph family and require IDs only for active note bindings', async () => {
  const { prepareDocxNotes } = await import('../src/docx/notes.js')
  const { verifyReference } = await import('../src/projection-files.js')
  const note = { t: 'Note', c: [{ t: 'Para', c: [{ t: 'Str', c: 'note' }] }] }
  const document = { 'pandoc-api-version': [1,23,1,1] as const, meta: {}, blocks: [{ t: 'Para', c: [note] }] }
  const style = withoutType(definition('HouseFootnote', 'Footnote Text'))
  const read = (defs: string) => verifyReference(packageBytes(defs) as Uint8Array<ArrayBuffer>, 'docx', budget, new AbortController().signal, 'note.docx')
  const reference = await read(style)
  expect(prepareDocxNotes(document, undefined, reference).nativeParagraph).toBe('HouseFootnote')
  for (const defs of [withoutId(style), withoutId(definition('Marker', 'Footnote Reference', c))]) {
    const ref = await read(defs)
    expect(prepareDocxNotes({ ...document, blocks: [] }, undefined, ref).count).toBe(0)
    expect(() => prepareDocxNotes(document, undefined, ref)).toThrow(/stable.*ID/i)
  }
})

test('a writer cannot drop the aliases of an active bound reference style', async () => {
  const defs = definition(technical, technical, p, aliases('Other,Another'))
  await expect(run({ reference: packageBytes(defs) })).rejects.toThrow(/changed.*aliases/i)
})

test('an output-only ID-less active definition diagnoses the missing stable ID', async () => {
  await expect(run({ defs: withoutId(definition(technical)) })).rejects.toThrow(/stable.*ID/i)
})

test('writer receives a typed copy for active defaulted paragraphs while the caller reference stays intact', async () => {
  const active = withoutType(definition(technical)), idle = withoutType(definition('Draft'))
  const defs = active + idle
  const reference = packageBytes(defs, undefined, defs)
  const original = reference.slice()
  const ledger = createRuntimeBudget(8_000_000)
  const controller = new AbortController()
  await expect(run({ reference, defs, effects: defs, options: { accounting: ledger, signal: controller.signal },
    observe: (_ast, writerReference) => {
      for (const path of ['word/styles.xml', 'word/stylesWithEffects.xml']) {
        const xml = readStyles(writerReference!, path)
        expect(xml).toContain(idle)
        expect(xml).toMatch(/<x:style[^>]*x:type="paragraph"[^>]*><x:name foreign:val="unchanged" x:val='IDML-P-epigraph'/)
      }
      controller.abort()
    }
  })).rejects.toMatchObject({ name: 'AbortError' })
  expect(reference).toEqual(original)
  expect(ledger.ownedBytes).toBe(0)
})

test('distinct active sets name each writer reference by its bytes and keep the original receipt identity', async () => {
  const ids = [technical, 'IDML-P-aside']
  const defs = ids.map(id => withoutType(definition(id))).join('')
  const reference = packageBytes(defs)
  const hash = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex')
  const filenames = new Set<string>()
  for (const [index, role] of ['epigraph', 'aside'].entries()) {
    const result = await run({ reference, defs, roles: [[role]], uses: '<x:p><x:pPr><x:pStyle x:val="' + ids[index] + '"/></x:pPr></x:p>',
      observe: (_ast, bytes, filename) => {
        expect(filename).toBe('ref-' + hash(bytes!) + '.docx')
        filenames.add(filename!)
      } })
    expect(result.receipt.options.reference).toEqual({ originalPath: 'house.docx', filename: 'ref-' + hash(reference) + '.docx', sha256: hash(reference) })
  }
  expect(filenames.size).toBe(2)
})
