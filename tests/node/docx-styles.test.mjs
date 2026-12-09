import assert from 'node:assert/strict'
import { test } from 'node:test'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createIdmlClient, projectDocument, runtimeProfiles } from '@spectral_labs/idmlflow'
import { createNodeIdmlWorkerFactory, createNodePandocAstPort } from '@spectral_labs/idmlflow/node'

const fixtures = resolve('tests/fixtures/native-notes')
const hash = bytes => createHash('sha256').update(bytes).digest('hex')
const paragraph = (name, kind, role) => ({ source: { category: 'paragraph', name }, target: { kind }, roles: role ? [role] : [] })
test('saved mapped IDML uses the resolved primary Word styles and source numbering', async t => {
  const folder = await mkdtemp(join(tmpdir(), 'idmlflow-role-styles-'))
  t.after(() => rm(folder, { recursive: true, force: true }))
  assert.match(execFileSync('pandoc', ['--version'], { encoding: 'utf8' }), /^pandoc 3\.9\n/)
  await writeFile(join(folder, 'stock.docx'), execFileSync('pandoc', ['--print-default-data-file=reference.docx']))
  execFileSync('python3', [join(fixtures, 'style-variants.py'), folder])
  const budget = { ...runtimeProfiles.cli.pandoc, maxRssBytes: 1024 ** 3 }
  const port = createNodePandocAstPort({ pandocWasmPath: resolve('assets/pandoc/pandoc.wasm'), budget, timeoutMs: 30000 })
  const client = createIdmlClient({ limits: runtimeProfiles.cli.engine, workerFactory: createNodeIdmlWorkerFactory() })
  t.after(async () => { await client.dispose(); await port.dispose() })
  const opened = (await client.open({ bytes: new Uint8Array(await readFile(join(folder, 'roles.idml'))), manifest: [] })).value
  const editorial = (await client.buildEditorial(opened, {})).value
  const roles = ['first-paragraph', 'epigraph', 'figure-caption', 'ordered-list-abc', 'largecaps']
  const mapped = (await client.applyMapping(editorial, {
    name: 'Word styles', roles, rules: [
      { ...paragraph('Chapter', 'Header'), target: { kind: 'Header', level: 1 } }, paragraph('Body', 'Para'), paragraph('First', 'Para', roles[0]),
      paragraph('Quote', 'BlockQuote', roles[1]), paragraph('Caption', 'Para', roles[2]), paragraph('Items', 'NativeList', roles[3]),
      paragraph('Footnote', 'Para', roles[0]), { source: { category: 'character', name: 'Term' }, target: { kind: 'Span' }, roles: [roles[4]] },
      { source: { category: 'character', name: 'Appel de note' }, target: { kind: 'Neutral' } }
    ]
  })).value
  for (const variant of ['default', 'stock', 'unnamed', 'explicit', 'independent', 'unbound-custom']) await t.test(variant, async () => {
    const custom = !['default', 'stock', 'unnamed'].includes(variant)
    const ref = variant === 'default' ? undefined : { filename: 'reference.docx', bytes: new Uint8Array(await readFile(join(folder, custom ? 'house.docx' : variant + '.docx'))) }
    const wordStyleNames = custom ? [
      { family: 'character', roles: ['largecaps'], name: 'Caps & "Letters"', referenceStyleId: 'PressCaps' },
      ...(variant === 'explicit' ? [{ family: 'paragraph', roles: ['first-paragraph'], name: 'First Paragraph', referenceStyleId: 'FirstParagraph' }] :
        variant === 'independent' ? [{ family: 'paragraph', roles: ['first-paragraph'], name: 'Opening Paragraph' }] : [])
    ] : undefined
    const result = projectDocument(client, mapped, { format: 'docx' }, port, { read: assert.fail }, { budget, referenceDoc: ref, wordStyleNames })
    if (variant === 'unbound-custom') { await assert.rejects(result, /customized.*explicit/i); return }
    const artifact = await result, output = join(folder, variant + '-saved.docx')
    await writeFile(output, artifact.bytes)
    const saved = await readFile(output)
    assert.deepEqual(artifact.receipt.artifact, { byteLength: saved.length, sha256: hash(saved) })
    if (ref) assert.equal(artifact.receipt.options.reference.sha256, hash(ref.bytes))
    const { styles, body, notes, noteRuns, numbering } = JSON.parse(execFileSync('python3', [join(fixtures, 'inspect-styles.py'), output], { encoding: 'utf8' }))
    if (variant === 'unnamed') assert.deepEqual(styles.UnusedHouse.slice(0,3), ['paragraph', null, 'BodyText'])
    const firstId = variant === 'independent' ? 'IDML-P-first-paragraph' : 'FirstParagraph'
    const caps = custom ? 'PressCaps' : 'IDML-C-largecaps', quote = custom ? 'PressQuote' : 'IDML-P-epigraph'
    for (const [passage, id, name] of [['Automatic passage', 'FirstParagraph', 'First Paragraph'], ['Mapped first', firstId, variant === 'independent' ? 'Opening Paragraph' : 'First Paragraph'],
    ['Opening quotation', quote, 'Epigraph'], ['Plate caption', 'IDML-P-figure-caption', 'Figure Caption'], ['Counted item', 'IDML-P-ordered-list-abc', 'Ordered List ABC']]) {
      assert.equal(body[passage][0], id, passage)
      assert.deepEqual(styles[id].slice(0, 2), ['paragraph', name])
    }
    assert.deepEqual(body['Plate caption'][1], [caps])
    assert.deepEqual(styles[caps].slice(0, 2), ['character', custom ? 'Caps & "Letters"' : 'Large Capitals'])
    assert.deepEqual(noteRuns, [caps])
    assert.equal(numbering, 'decimal')
    assert.deepEqual(notes, Array(3).fill(variant === 'explicit' ? 'FirstParagraph' : 'FootnoteText'))
    assert.deepEqual(styles.FirstParagraph.slice(2, 4), ['BodyText', 'BodyText'])
    if (custom) {
      assert.equal(styles.FirstParagraph[5], '579')
      assert.deepEqual(styles[quote].slice(2, 6), ['BodyText', 'Caption', 'PressCaps', '753'])
      assert.equal(styles[caps][6], '872345')
    }
    const resolved = artifact.receipt.options.docx.styles
    assert.equal(resolved.length, 5)
    for (const style of resolved) assert.deepEqual(styles[style.styleId].slice(0, 2), [style.family, style.name])
  })
})
