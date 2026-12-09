import { expect, test } from 'vitest'
import { writeProjection, type ProjectionOptions } from '../src/projection.js'
import type { PandocAstPort } from '../src/pandoc/port.js'
import { word } from '../src/docx/xml.js'
import { createRuntimeBudget } from '../src/runtime-accounting.js'
import { zip } from './fixtures/assembly.js'
import { budget } from './fixtures/projection-book.js'
import { execFileSync } from 'node:child_process'

const enc = new TextEncoder()
const p = 'paragraph', c = 'character'
const div = (roles: string[]) => ({ t: 'Div', c: [['', roles, []], [{ t: 'Para', c: [{ t: 'Str', c: 'text' }] }]] })
const definition = (id: string, name = id, family = p, extra = '') =>
  '<x:style x:type="' + family + '" x:styleId="' + id + '"><x:name foreign:val="unchanged" x:val=\'' + name + '\'/>' + extra + '</x:style>'
const technical = 'IDML-P-epigraph'
function packageBytes(defs: string, uses = '<x:p><x:pPr><x:pStyle x:val="' + technical + '"/></x:pPr></x:p>', effects?: string) {
  const styles = (s: string) => '<x:styles xmlns:x="' + word + '" xmlns:foreign="urn:extra">' + s + '</x:styles>'
  return zip([
    ['[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>'],
    ['word/document.xml', '<x:document xmlns:x="' + word + '"><x:body>' + uses + '</x:body></x:document>'],
    ['word/styles.xml', styles(defs)], ...(effects === undefined ? [] : [['word/stylesWithEffects.xml', styles(effects)]])
  ].map(([name, xml]) => [name, enc.encode(xml)]))
}
const entry = (roles: string[], name: string, referenceStyleId?: string) => ({ family: p, roles, name, ...(referenceStyleId ? { referenceStyleId } : {}) })
function run({ options = {}, reference, defs = definition(technical), effects, uses, roles = [['epigraph']], format = 'docx', observe }:
  { options?: object; reference?: Uint8Array; defs?: string; effects?: string; uses?: string; roles?: string[][]; format?: 'docx' | 'markdown'; observe?: (ast: unknown) => void } = {}) {
  const projection = { ast: { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: roles.map(div) }, resources: [], capabilities: [], receipt: { paragraphs: [], target: { format, metadata: {} } } }
  const port = {
    async exportAst(ast: unknown) {
      observe?.(ast); return {
        bytes: packageBytes(defs, uses, effects), runtimeVersion: '3.9',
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
  const defs = definition('House', 'Existing') + definition('IDML-P-two+one')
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
  ['two tuples bind same style', { roles: [['epigraph'], ['other']], reference: packageBytes(definition('House', 'Reference')), options: { wordStyleNames: [entry(['epigraph'], 'A', 'House'), entry(['other'], 'B', 'House')] } }, /multiple tuples|already bound/i],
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
