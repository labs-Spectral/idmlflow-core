import { expect, test } from 'vitest'
import { verifyReference } from '../src/projection-files.js'
import { writeProjection } from '../src/projection.js'
import { budget } from './fixtures/projection-book.js'
import type { PandocAstPort } from '../src/pandoc/port.js'
import type { PandocDocument } from '../src/pandoc/types.js'

import { createRuntimeBudget } from '../src/runtime-accounting.js'
import { prepareDocxNotes, finalizeDocxNotes } from '../src/docx/notes.js'
import { editDocxPackage } from '../src/docx/package.js'
import { zip } from './fixtures/assembly.js'
import { word } from '../src/docx/xml.js'

const para = (...c: unknown[]) => ({ t: 'Para', c })
const text = { t: 'Str', c: 'later' }
const div = (first: unknown) => ({ t: 'Div', c: [['', ['role'], []], [first]] })
const doc = (first: unknown): PandocDocument => ({
  'pandoc-api-version': [1, 23, 1, 1], meta: {},
  blocks: [para({ t: 'Note', c: [first, div(para(text))] })],
})
for (const [name, first] of Object.entries({ empty: div(para()), structural: { t: 'BlockQuote', c: [para(text)] } })) {
  test('an authored ' + name + ' leading block cannot authorize merging a later paragraph', async () => {
    const projection = { ast: doc(first), resources: [], capabilities: [], receipt: { paragraphs: [], target: { format: 'docx', metadata: {} } } }
    const port = { async exportAst() { throw Error('Unexpected writer invocation') } } as unknown as PandocAstPort
    await expect(writeProjection({ format: 'docx' }, port, { read: () => { throw Error() } }, { budget },
      async () => ({ projection, generation: 1, versions: {}, diagnostics: [] }) as never)).rejects.toThrow(/leading note block/i)
  })
}

const nativeRun = '<x:r><x:rPr><x:rStyle x:val="FootnoteReference"/></x:rPr><x:footnoteRef/></x:r>'
const noteProperties = '<x:pPr><x:pStyle x:val="FootnoteText"/></x:pPr>'
const sentinel = '<x:bookmarkStart x:id="4" x:name="IdmlNote0"/>'
const target = '<x:p>' + noteProperties + sentinel + '<x:r><x:t>alpha</x:t></x:r><x:bookmarkEnd x:id="4"/></x:p>'
const fallback = '<x:p>' + noteProperties + nativeRun + '</x:p>'
const one = (body: string) => '<x:footnotes xmlns:x="' + word + '"><x:footnote x:id="8">' + body + '</x:footnote></x:footnotes>'
function packageParts(notes: string) {
  const main = '<x:document xmlns:x="' + word + '"><x:body><x:p>' + nativeRun.replace('footnoteRef/', 'footnoteReference x:id="8"/') + '</x:p></x:body></x:document>'
  return [
    ['word/document.xml', main],
    ['word/_rels/document.xml.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>'],
    ['[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>'],
    ['word/footnotes.xml', notes],
  ].map(([name, xml]) => [name, new TextEncoder().encode(xml)] as [string, Uint8Array])
}
const input = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [para({ t: 'Note', c: [div(para(text))] })] } as const
const plan = () => prepareDocxNotes(structuredClone(input))
test.each([
  ['misplaced private anchor', one(fallback + '<x:tbl/>' + target), /intervening/i],
  ['duplicate private anchor', one(fallback + target.replace(sentinel, sentinel + sentinel)), /duplicate/i],
  ['non-XML whitespace in synthetic paragraph', one(fallback.replace('</x:p>', '\u00A0</x:p>') + target), /synthetic/i],
  ['authored content in synthetic paragraph', one(fallback.replace('</x:p>', '<x:r><x:t>keep</x:t></x:r></x:p>') + target), /synthetic/i],
  ['conflicting native/body identity', one(fallback + target).replace('x:id="8"', 'x:id="9"'), /reference ids/i],
  ['malformed XML', '<w:x>', /xml|prefix/i],
  ['ambiguous private end', one(fallback + target.replace(sentinel, sentinel + '<x:bookmarkStart x:id="4" x:name="authored"/>')), /bookmark id/i],
  ['different reference family in note', one(fallback + target.replace('FootnoteText', 'BodyText')), /note paragraph style/i],
])('%s fails within the accounted writer boundary', async (_label, notes, reason) => {
  const accounting = createRuntimeBudget(4_000_000)
  await expect(editDocxPackage(zip(packageParts(notes as string)), budget, new AbortController().signal, accounting, undefined,
    parts => finalizeDocxNotes(parts, plan()))).rejects.toThrow(reason as RegExp)
  expect(accounting.ownedBytes).toBe(0)
})
test('duplicate package paths fail before the edit callback', async () => {
  const rows = packageParts(one(fallback + target))
  const alternate = 'word/documenX.xml'
  const data = zip([...rows, [alternate, rows[0][1]]])
  // Use two legitimate local records, then duplicate the second name in both
  // its local and central headers so constructing the fixture emits no warning.
  const bytes = Buffer.from(data.buffer)
  for (let i = bytes.indexOf(alternate); i >= 0; i = bytes.indexOf(alternate, i + 1)) bytes.write('word/document.xml', i)
  await expect(editDocxPackage(data, budget, new AbortController().signal, undefined, undefined, async () => {
    throw Error('unexpected transform')
  })).rejects.toThrow(/duplicat/i)
})
test('cancellation and shared capacity failures release part, index and serializer ownership', async () => {
  const data = zip(packageParts(one(fallback + target)))
  const controller = new AbortController()
  const ledger = createRuntimeBudget(4_000_000)
  await expect(editDocxPackage(data, budget, controller.signal, ledger, undefined, async parts => {
    await parts.xml('word/document.xml', () => { controller.abort() })
    await parts.xml('word/footnotes.xml', () => {})
  })).rejects.toMatchObject({ name: 'AbortError' })
  expect(ledger.ownedBytes).toBe(0)
  const tight = createRuntimeBudget(8 * data.length + 200)
  await expect(editDocxPackage(data, budget, new AbortController().signal, tight, undefined,
    parts => finalizeDocxNotes(parts, plan()))).rejects.toThrow(/capacity/)
  expect(tight.ownedBytes).toBe(0)
})
test('modified expanded and compressed package sizes both obey the output bound', async () => {
  const data = zip([['note.xml', new TextEncoder().encode('<a/>')]])
  const signal = new AbortController().signal
  for (const [cap, replacement, message] of [[300, '<b>' + 'z'.repeat(310) + '</b>', /expanded/i],
    [data.length, '<a>one</a>', /final docx/i]] as const) {
    await expect(editDocxPackage(data, { ...budget, maxOutputBytes: cap }, signal, undefined, undefined, async parts => {
      await parts.xml('note.xml', () => replacement)
    })).rejects.toThrow(message)
  }
})

test('edited XML must still be well formed before it can become a package member', async () => {
  const raw = zip([['styles.xml', new TextEncoder().encode('<s/>')]])
  await expect(editDocxPackage(raw, budget, new AbortController().signal, undefined, undefined, async parts => {
    await parts.xml('styles.xml', () => '<s>')
  })).rejects.toThrow(/XML/)
})

test('a private bookmark repeated in another Word story fails', async () => {
  const story = '<x:hdr xmlns:x="' + word + '">' + sentinel + '</x:hdr>'
  const rows = packageParts(one(fallback + target))
  const manifest = new TextDecoder().decode(rows[2][1]).replace('</Types>', '<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>')
  rows[2][1] = new TextEncoder().encode(manifest)
  const raw = zip([...rows, ['word/header1.xml', new TextEncoder().encode(story)]])
  await expect(editDocxPackage(raw, budget, new AbortController().signal, undefined, undefined,
    parts => finalizeDocxNotes(parts, plan()))).rejects.toThrow(/bookmark/)
})

test('direct native note verification returns the original package bytes', async () => {
  const direct = { ...input, blocks: [para({ t: 'Note', c: [para(text)] })] }
  const xml = one('<x:p>' + noteProperties + nativeRun + '<x:r><x:t> later</x:t></x:r></x:p>')
  const data = zip(packageParts(xml))
  const finalized = await editDocxPackage(data, budget, new AbortController().signal, undefined, undefined,
    parts => finalizeDocxNotes(parts, prepareDocxNotes(direct)))
  expect(finalized).toBe(data)
})

const directInput = { ...input, blocks: [para({ t: 'Note', c: [para(text)] })] }
const directContent = '<x:r><x:t>authored</x:t></x:r>'
test.each([
  ['content before the native marker', '<x:p>' + noteProperties + directContent + nativeRun + directContent + '</x:p>'],
  ['structural leading child', '<x:tbl/><x:p>' + noteProperties + nativeRun + directContent + '</x:p>'],
])('direct-only notes reject %s', async (_name, children) => {
  const raw = zip(packageParts(one(children)))
  await expect(editDocxPackage(raw, budget, new AbortController().signal, undefined, undefined,
    parts => finalizeDocxNotes(parts, prepareDocxNotes(directInput)))).rejects.toThrow(/first|start/i)
})
test.each([
  ['wrong relationships root', 1, '<Relationships ', '<Other ', '</Relationships>', '</Other>'],
  ['missing relationship ID', 1, ' Id="r1"', '', '', ''],
  ['invalid relationship ID', 1, 'Id="r1"', 'Id="1a"', '', ''],
  ['duplicate relationship ID', 1, '</Relationships>', '<Relationship Id="r1" Type="urn:custom" Target="more.xml"/></Relationships>', '', ''],
  ['invalid internal target mode', 1, 'Id="r1"', 'Id="r1" TargetMode="remote"', '', ''],
  ['wrong content types root', 2, '<Types ', '<Other ', '</Types>', '</Other>'],
] as const)('footnote packaging rejects %s', async (_name, index, before, after, closing, newClosing) => {
  const rows = packageParts(one(fallback + target))
  const source = new TextDecoder().decode(rows[index][1]).replace(before, after)
  rows[index][1] = new TextEncoder().encode(closing ? source.replace(closing, newClosing) : source)
  await expect(editDocxPackage(zip(rows), budget, new AbortController().signal, undefined, undefined,
    parts => finalizeDocxNotes(parts, plan()))).rejects.toThrow(/relationship|content type/i)
})
test('a nonstandard header path cannot publish an extra private anchor', async () => {
  const rows = packageParts(one(fallback + target))
  const path = 'word/layout/folio.xml'
  const types = new TextDecoder().decode(rows[2][1]).replace('</Types>', '<Override PartName="/' + path + '" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>')
  rows[2][1] = new TextEncoder().encode(types)
  rows.push([path, new TextEncoder().encode('<x:hdr xmlns:x="' + word + '">' + sentinel + '</x:hdr>')])
  await expect(editDocxPackage(zip(rows), budget, new AbortController().signal, undefined, undefined,
    parts => finalizeDocxNotes(parts, plan()))).rejects.toThrow(/bookmark/)
})

test('reference bookmarks use declared story types with the manifest last', async () => {
  const encoder = new TextEncoder()
  const path = 'word/folio/even.story'
  const rows: [string, Uint8Array][] = [
    ['word/document.xml', encoder.encode('<x:document xmlns:x="' + word + '"/>')],
    [path, encoder.encode('<x:ftr xmlns:x="' + word + '"><x:p><x:bookmarkStart x:id="0" x:name="IDMLNOTE0"/><x:bookmarkEnd x:id="0"/></x:p></x:ftr>')],
    ['[Content_Types].xml', encoder.encode('<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Default Extension="story" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>')],
  ]
  const signal = new AbortController().signal
  const reference = await verifyReference(zip(rows), 'docx', budget, signal, 'folio.docx')
  const writer = prepareDocxNotes(structuredClone(input), undefined, reference)
  expect([...writer.bookmarks.keys()]).toEqual(['IdmlNote1'])
})

test('an undeclared canonical header cannot retain a private bookmark', async () => {
  const story = '<x:hdr xmlns:x="' + word + '">' + sentinel + '<x:bookmarkEnd x:id="4"/></x:hdr>'
  const rows = packageParts(one(fallback + target))
  rows.push(['word/header1.xml', new TextEncoder().encode(story)])
  await expect(editDocxPackage(zip(rows), budget, new AbortController().signal, undefined, undefined,
    parts => finalizeDocxNotes(parts, plan()))).rejects.toThrow(/bookmark/)
})

test.each([
  ['header', 'header1.xml', 'word/header1.xml'],
  ['header', '../stories/folio.xml', 'stories/folio.xml'],
  ['footer', '/word/layout/even.xml', 'word/layout/even.xml'],
])('a relationship-linked %s at %s cannot retain a private bookmark under the generic XML default', async (kind, targetPath, path) => {
  const rows = packageParts(one(fallback + target))
  const encoder = new TextEncoder(), decoder = new TextDecoder()
  const rewrite = (index: number, before: string, replacement: string) => {
    rows[index][1] = encoder.encode(decoder.decode(rows[index][1]).replace(before, replacement))
  }
  const relNs = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
  rewrite(0, '</x:body>', '<x:sectPr><x:' + kind + 'Reference xmlns:r="' + relNs + '" x:type="default" r:id="r2"/></x:sectPr></x:body>')
  rewrite(1, '</Relationships>', '<Relationship Id="r2" Type="' + relNs + '/' + kind + '" Target="' + targetPath + '"/></Relationships>')
  rewrite(2, '</Types>', '<Default Extension="xml" ContentType="application/xml"/></Types>')
  const tag = kind === 'header' ? 'hdr' : 'ftr'
  rows.push([path, encoder.encode('<x:' + tag + ' xmlns:x="' + word + '"><x:p>' + sentinel + '<x:r><x:t>folio</x:t></x:r><x:bookmarkEnd x:id="4"/></x:p></x:' + tag + '>')])
  await expect(editDocxPackage(zip(rows), budget, new AbortController().signal, undefined, undefined,
    parts => finalizeDocxNotes(parts, plan()))).rejects.toThrow(/bookmark|story content type/i)
})
