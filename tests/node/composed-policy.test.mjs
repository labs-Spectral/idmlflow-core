import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { test } from 'node:test'
import { checkComposition, composeDocument, createIdmlClient, createRuntimeBudget, runtimeProfiles } from '@spectral_labs/idmlflow'
import { createNodeIdmlWorkerFactory, createNodePandocAstPort } from '@spectral_labs/idmlflow/node'

const source = (name) => ({ files: [{ relativePath: 'Survey.idml', file: new Blob([execFileSync('python3',
  ['tests/fixtures/synthetic/pandoc/projection.py', name])]) }] })
const rules = [
  { source: { category: 'paragraph', name: 'Drop' }, target: { kind: 'Delete' } },
  { source: { category: 'character', name: 'Strong' }, target: { kind: 'Strong' } },
]
const codes = {
  'link-page-number-text': 1, 'link-removed-excluded-target': 2, 'link-removed-mapping-removed-target': 1,
  'link-removed-non-portable-target': 7, 'link-removed-page-destination': 1, 'link-removed-source-document': 3,
  'link-removed-unresolved-target': 1, 'link-without-text': 2,
}

test('a reviewed native policy loss can be corrected, bound and written once with the real Node writer', async t => {
  const { engine: limits, pandoc: budget, timeoutMs } = runtimeProfiles.cli
  const ledger = createRuntimeBudget(1200 * 2 ** 20)
  const client = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
  const writer = createNodePandocAstPort({ pandocWasmPath: resolve('assets/pandoc/pandoc.wasm'), budget, timeoutMs })
  t.after(async () => { await writer.dispose(); await client.dispose() })
  let exports = 0
  const port = { ...writer, async exportAst(...args) { exports++; return writer.exportAst(...args) } }
  const options = { budget, accounting: ledger }
  const occurrences = ['one', 'two'].map(id => ({ id, mapping: { rules }, source: source('pandoc-policy-links') }))
  const request = { order: { source: 'manual', modifiedByUser: true }, occurrences, referencePolicy: 'strict',
    target: { format: 'markdown', markdownMediaDirectory: 'media' } }
  const check = r => checkComposition(client, r, port, options)
  const strict = await check(request)
  assert.equal(strict.binding, null)
  assert.equal(strict.counts.corrections, 36)
  for (const occurrence of occurrences) {
    const local = strict.issues.filter(i => i.kind === 'correction' && i.occurrenceId === occurrence.id)
    assert.deepEqual(Object.fromEntries(Object.keys(codes).map(code => [code, local.filter(i => i.diagnostic.code === code).length])), codes)
    assert.ok(local.every(i => i.diagnostic.part === 'Stories/Main.xml' && i.diagnostic.locator))
  }
  await assert.rejects(composeDocument(client, request, port, options), { name: 'CompositionError' })
  request.referencePolicy = 'keep-text'
  const ready = await check(request)
  assert.equal(ready.exportable, true, JSON.stringify(ready.issues))
  assert.equal(ready.counts.corrections, 0)
  const broken = { ...request, occurrences: [occurrences[0], { ...occurrences[1], mapping: {} }] }
  const failed = await check(broken)
  assert.equal(failed.exportable, false)
  assert.equal(failed.cost.occurrencesPrepared, 1)
  assert.ok(failed.issues.some(i => i.kind === 'blocker' && i.occurrenceId === 'two' && i.diagnostic.code === 'unmapped'))
  await assert.rejects(composeDocument(client, broken, port, options), { name: 'CompositionError' })
  await assert.rejects(composeDocument(client, { ...request, occurrences: [...occurrences].reverse() }, port,
    { ...options, expectedBinding: ready.binding }), error => error.diagnostic?.code === 'composition-binding-mismatch')
  assert.equal(exports, 0)
  assert.equal(ledger.ownedBytes, 0)
  for (const format of ['docx', 'odt']) {
    const bytes = execFileSync('python3', ['tests/fixtures/writers/reference.py', format, 'restart-notes'])
    const refused = await check({ ...request, target: { format, referenceDoc: { filename: 'house.' + format, bytes: Uint8Array.from(bytes) } } })
    assert.equal(refused.binding, null)
    assert.ok(refused.issues.some(i => i.occurrenceId === null && i.diagnostic.code === 'composition-note-numbering'), JSON.stringify(refused.issues))
  }
  const raw = { ...occurrences[0], mapping: { rules: [rules[0], { source: rules[1].source,
    target: { kind: 'RawInline', format: 'html', adapterVersion: '1' } }] } }
  const rawRefusal = await check({ ...request, occurrences: [raw] })
  assert.equal(rawRefusal.binding, null)
  assert.ok(rawRefusal.issues.some(i => i.kind === 'blocker' && i.occurrenceId === 'one' &&
    /raw/i.test(i.diagnostic.message)), JSON.stringify(rawRefusal.issues))
  assert.equal(exports, 0)
  const out = await composeDocument(client, request, port, { ...options, expectedBinding: ready.binding })
  assert.equal(exports, 1)
  assert.deepEqual(out.receipt.issues, ready.issues)
  assert.deepEqual(out.receipt.counts, { ...ready.counts, byCode: { ...ready.counts.byCode } })
  assert.deepEqual(Object.keys(out.files), [])
  const markdown = new TextDecoder().decode(out.bytes)
  for (const label of ['missing', 'filtered', 'excluded', 'duplicate', '**label3**', '**continued**']) assert.ok(markdown.includes(label), label)
  assert.doesNotMatch(markdown, /file:\/|Hidden%2eINDD|source\/Other\.indd/i)
  assert.match(markdown, /\*\*label0\*\*\]\(https:\/\/example.test\/report\)/)
  assert.match(markdown, /\[chapter\]\(#ch1_a\d+\)/)
  assert.match(markdown, /\[chapter\]\(#ch2_a\d+\)/)
  const corrected = { ...request, referencePolicy: 'strict', occurrences: [{ ...occurrences[1], mapping: {},
    source: source('composed-math-link') }] }
  const eligible = await check(corrected)
  assert.equal(eligible.exportable, true, JSON.stringify(eligible.issues))
  assert.equal(eligible.counts.corrections, 0)
  const formula = await composeDocument(client, corrected, port, { ...options, expectedBinding: eligible.binding })
  assert.match(new TextDecoder().decode(formula.bytes), /\[\$x\$\]\(https:\/\/example.test\/survey\)/)
  assert.equal(exports, 2)
  for (const format of ['docx', 'odt']) {
    const office = { ...request, target: { format } }
    const passed = await check(office)
    assert.equal(passed.exportable, true, JSON.stringify(passed.issues))
    const artifact = await composeDocument(client, office, port, { ...options, expectedBinding: passed.binding })
    assert.deepEqual(artifact.receipt.issues, passed.issues)
    execFileSync('python3', ['tests/fixtures/writers/inspect_policy.py', format], { input: artifact.bytes })
  }
  const ambiguousFiles = source('pandoc-projection-media').files
  for (const folder of ['East', 'West']) ambiguousFiles.push({
    relativePath: folder + '/amb.gif', file: new Blob([Buffer.from('R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==', 'base64')]),
  })
  const ambiguous = await composeDocument(client, { ...request, occurrences: [{ id: 'shared', mapping: {},
    source: { files: ambiguousFiles } }] }, port, options)
  const placement = ambiguous.receipt.occurrences[0].media.find(m => m.originalReference === 'amb.gif')
  assert.equal(placement?.placeholder, 'ambiguous')
  assert.equal(placement?.assetKey, null)
  assert.match(new TextDecoder().decode(ambiguous.bytes), /Image unavailable \(ambiguous\)/)
  assert.equal(ledger.ownedBytes, 0)
})

test('composed DOCX resolves a shared still WebP and a distinct note image through the owning story', async t => {
  const { engine: limits, pandoc: budget, timeoutMs } = runtimeProfiles.cli
  const client = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
  const port = createNodePandocAstPort({ pandocWasmPath: resolve('assets/pandoc/pandoc.wasm'), budget, timeoutMs })
  t.after(async () => { await port.dispose(); await client.dispose() })
  const { webp, png } = JSON.parse(readFileSync('tests/fixtures/synthetic/media/formats.json', 'utf8'))
  const files = [
    { relativePath: 'Book.idml', file: new Blob([execFileSync('python3', ['tests/fixtures/writers/book.py', 'note-images'])]) },
    { relativePath: 'Links/plate.webp', file: new Blob([Buffer.from(webp.base64, 'base64')]) },
    { relativePath: 'Links/detail.png', file: new Blob([Buffer.from(png.base64, 'base64')]) },
  ]
  const mapping = { rules: [{ source: { category: 'paragraph', name: 'Body' }, target: { kind: 'Para' } }] }
  const request = { occurrences: [{ id: 'plates', source: { files }, scope: 'chapter', mapping }],
    order: { source: 'manual', modifiedByUser: false }, referencePolicy: 'strict', target: { format: 'docx' } }
  const ready = await checkComposition(client, request, port, { budget })
  assert.equal(ready.exportable, true, JSON.stringify(ready.issues))
  const artifact = await composeDocument(client, request, port, { budget, expectedBinding: ready.binding })
  const inspect = story => JSON.parse(execFileSync('python3', [
    'tests/fixtures/writers/inspect-repeated.py', 'docx', story,
  ], { input: artifact.bytes }))
  const body = inspect('document'), note = inspect('footnotes')
  assert.deepEqual(body.drawingSha256, [webp.sha256])
  assert.deepEqual(note.drawingSha256, [png.sha256, webp.sha256])
  assert.equal(note.drawingPaths[1], body.drawingPaths[0])
  assert.match(note.drawingPaths[1], /^word\/media\/rId[0-9]+\.webp$/)
  assert.deepEqual(artifact.receipt.occurrences[0].media.map(m => [m.location, m.sha256]), [
    [body.drawingPaths[0], webp.sha256], [note.drawingPaths[0], png.sha256], [note.drawingPaths[1], webp.sha256],
  ])
})
