import assert from 'node:assert/strict'
import { test } from 'node:test'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createIdmlClient, projectDocument, runtimeProfiles } from '@spectral_labs/idmlflow'
import { createNodeIdmlWorkerFactory, createNodePandocAstPort } from '@spectral_labs/idmlflow/node'

const fixture = resolve('tests/fixtures/native-notes')
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const rule = (category, name, kind, roles = []) => ({ source: { category, name }, target: { kind }, roles })
test('saved native DOCX notes preserve real paragraphs, references, formatting and styles', async t => {
  const folder = await mkdtemp(join(tmpdir(), 'idmlflow-word-notes-'))
  t.after(() => rm(folder, { recursive: true, force: true }))
  assert.match(execFileSync('pandoc', ['--version'], { encoding: 'utf8' }), /^pandoc 3\.9\n/)
  await writeFile(join(folder, 'base.docx'), execFileSync('pandoc', ['--print-default-data-file=reference.docx']))
  execFileSync('python3', [join(fixture, 'variants.py'), join(fixture, 'Archive-notes.idml'), folder])
  const budget = { ...runtimeProfiles.cli.pandoc, maxRssBytes: 1024 ** 3 }
  const writer = createNodePandocAstPort({ pandocWasmPath: resolve('assets/pandoc/pandoc.wasm'), budget, timeoutMs: 30000 })
  const client = createIdmlClient({ limits: runtimeProfiles.cli.engine, workerFactory: createNodeIdmlWorkerFactory() })
  t.after(async () => { await writer.dispose(); await client.dispose() })
  function find(node, type) {
    if (!node || typeof node !== 'object') return
    if (node.t === type) return node
    for (const child of Object.values(node)) {
      const result = find(child, type)
      if (result) return result
    }
  }
  for (const name of ['neutral', 'wrapped', 'shared', 'identifier', 'identified-role', 'reference', 'nested', 'alternate', 'default-family', 'header']) await t.test(name, async () => {
    const identified = ['identifier', 'identified-role', 'nested', 'alternate', 'default-family'].includes(name), wrapped = ['wrapped', 'shared', 'identified-role', 'reference', 'header'].includes(name)
    const bytes = await readFile(identified ? join(folder, 'derived.idml') : join(fixture, 'Archive-notes.idml'))
    if (!identified) assert.equal(sha256(bytes), '65df0d57aefba992ffd21186ee510d8e843f1f1938f687f86a1f2940bd8ae7c6')
    const opened = (await client.open({ bytes: new Uint8Array(bytes), manifest: [] })).value
    const toPandoc = client.toPandoc
    try {
      const editorial = (await client.buildEditorial(opened, {})).value
      const mapped = (await client.applyMapping(editorial, { name, roles: ['footnote', 'annotation'], rules: [
        rule('paragraph', 'Body', 'Para', name === 'shared' ? ['footnote'] : []),
        rule('paragraph', 'Footnote', wrapped ? 'Para' : 'Neutral', wrapped ? ['footnote'] : []),
        ...(name === 'neutral' ? [] : [rule('character', 'Appel de note', 'Neutral')]),
        rule('character', 'Annotation', 'Span', ['annotation']), rule('character', 'Stress', 'Emph'),
      ] })).value
      const refName = ['alternate', 'default-family', 'header'].includes(name) ? name + '.docx' : 'house.docx'
      const referenceDoc = identified || name === 'reference' || name === 'header'
        ? { filename: refName, bytes: new Uint8Array(await readFile(join(folder, refName))) } : undefined
      client.toPandoc = async (...args) => {
        const result = await toPandoc(...args)
        const first = find(result.value.ast, 'Note').c[0]
        assert.equal(first.t, identified || wrapped ? 'Div' : 'Para')
        if (identified) assert.equal(first.c[0][0], 'IdmlNote0')
        if (wrapped) assert.deepEqual(first.c[0][1], ['footnote'])
        if (name === 'nested') {
          // This supplemental writer-AST case really nests Emph inside the
          // named Span. The unmodified IDML case above emits adjacent marks.
          const span = find(first, 'Span')
          span.c[1] = [{ t: 'Emph', c: span.c[1] }]
          assert.equal(span.c[1][0].t, 'Emph')
          find(first, 'Para').c.push({ t: 'Link', c: [['', [], []], [{ t: 'Str', c: 'Map' }], ['https://example.org/map', '']] })
        }
        return result
      }
      const out = await projectDocument(client, mapped, { format: 'docx' }, writer, { read: assert.fail }, { budget, referenceDoc })
      const path = join(folder, name + '.docx')
      await writeFile(path, out.bytes)
      const saved = await readFile(path)
      assert.deepEqual(out.receipt.artifact, { byteLength: saved.length, sha256: sha256(saved) })
      const facts = JSON.parse(execFileSync('python3', [join(fixture, 'inspect-notes.py'), path]))
      assert.deepEqual(facts.counts, [1, 2])
      assert.deepEqual(facts.markers, [[1], [1, 0]])
      const nativeBody = ['alternate', 'default-family'].includes(name) ? 'HouseFootnoteBody' : 'FootnoteText'
      const nativeMarker = ['alternate', 'default-family'].includes(name) ? 'HouseFootnoteMarker' : 'FootnoteReference'
      assert.deepEqual(facts.markerStyles, Array(4).fill(nativeMarker))
      assert.deepEqual(facts.styles, Array(3).fill(referenceDoc && wrapped ? 'HouseNote' : nativeBody))
      if (name === 'default-family') assert.equal(facts.nativeBodyType, 'paragraph')
      if (name === 'header') assert.deepEqual(facts.headerBookmarks, ['IdmlNote0'])
      assert.equal(facts.text[0][0], name === 'nested' ? ' \tHarbourentry.Indented.Map' : identified ? ' \tHarbourentry.Indented.' : ' \tHarbour entry.')
      assert.equal(facts.text[1][0], ' First bearing.')
      assert.equal(facts.text[1][1], 'Second bearing.')
      assert.deepEqual(facts.bookmarks, identified ? ['IdmlNote0'] : [])
      if (name === 'shared') assert.ok(facts.bodyStyles.includes('IDML-P-footnote'))
      if (identified) { assert.ok(facts.italic && facts.breaks === 1); assert.ok(facts.runs.includes('IDML-C-annotation')) }
      if (name === 'nested') {
        assert.deepEqual(facts.linkTargets, ['https://example.org/map'])
        assert.ok(facts.italicAnnotation)
      }
      if (referenceDoc) {
        assert.deepEqual(facts.house, ['IDML-P-footnote', 'BodyText', nativeBody, nativeMarker])
        assert.deepEqual([facts.indent, facts.tab, facts.markerColor], ['360', '845', '812345'])
        assert.equal(out.receipt.options.reference.sha256, sha256(referenceDoc.bytes))
      }
    } finally { client.toPandoc = toPandoc; await client.release(opened) }
  })
})
