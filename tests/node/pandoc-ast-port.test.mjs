import assert from 'node:assert/strict'
import { browserFacts } from './fixtures/browser-facts.mjs'
import { test } from 'node:test'
import { execFileSync, fork, spawn } from 'node:child_process'
import { PassThrough, Readable } from 'node:stream'
import { fileURLToPath } from 'node:url'
import { channel } from 'node:diagnostics_channel'
import { createHash } from 'node:crypto'
import { cp, mkdtemp, open, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { build } from 'vite'

const wasmPath = resolve('assets/pandoc/pandoc.wasm')
const budget = { maxInputBytes: 16000000, maxOutputBytes: 12000000, maxRssBytes: 1024 ** 3, maxDepth: 100, maxNodes: 100000, maxFiles: 8 }
const config = { pandocWasmPath: wasmPath, budget, timeoutMs: 30000 }
const ast = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{ t: 'Para', c: [{ t: 'Str', c: 'Tides' }] }] }
const hash = data => createHash('sha256').update(data).digest('hex')
const code = expected => error => error?.diagnostic?.code === expected
async function api() {
  const module = await import('@spectral_labs/idmlflow/node').catch(e => e.code === 'ERR_PACKAGE_PATH_NOT_EXPORTED' ? {} : Promise.reject(e))
  assert.equal(typeof module.createNodePandocAstPort, 'function', 'Node Pandoc port must be exported by the built package')
  return module
}
async function temporary(t) {
  const path = await mkdtemp(join(tmpdir(), 'idmlflow-node-'))
  t.after(() => rm(path, { recursive: true, force: true }))
  return path
}
async function book(withMediaDirectoryFixture = false) {
  // Bundle the existing typed browser fixture for this plain Node test runner.
  const bundle = await build({ configFile: false, logLevel: 'silent', build: { ssr: 'tests/fixtures/projection-book.ts', write: false } })
  const { bookFiles, limits, mapping, mediaDirectoryBooks } = await import('data:text/javascript;base64,' + Buffer.from(bundle.output[0].code).toString('base64'))
  const references = Object.fromEntries(['docx', 'odt'].map(fmt => [fmt, [...execFileSync('python3', ['tests/fixtures/writers/reference.py', fmt])]]))
  const mediaCases = withMediaDirectoryFixture ? mediaDirectoryBooks() : undefined
  return { inputs: mediaCases?.images ?? bookFiles(), limits, mapping, references, budget, mediaCases }
}
function facts(bytes, format) {
  const read = script => JSON.parse(execFileSync('python3', [script, format], { input: bytes }))
  const inspection = read('tests/fixtures/writers/inspect_writer.py')
  return { ...read('tests/node/fixtures/package-facts.py'), inspectionSha256: hash(JSON.stringify(inspection, null, 2)) }
}

test('Markdown roundtrips adjacent emphasis across the full note text', async () => {
  const { prepareWriterDocument } = await import('../../dist/projection-files.js')
  const { snapshotPandocAst, validateOwnedPandocAst } = await import('../../dist/pandoc/validate.js')
  const { createNodePandocAstPort } = await api()
  const str = c => ({ t: 'Str', c })
  const emph = (...c) => ({ t: 'Emph', c })
  const para = (...c) => ({ t: 'Para', c })
  const note = (...c) => ({ t: 'Note', c })
  const space = { t: 'Space' }
  const strong = (...c) => ({ t: 'Strong', c })
  const span = (id, ...c) => ({ t: 'Span', c: [[id, ['reading'], [['unit', 'm']]], c] })
  const link = { t: 'Link', c: [['', [], []], [emph(str('Gauge'))], ['https://example.org', '']] }
  const code = { t: 'Code', c: [['', [], []], '*ed. ref**.*'] }
  const raw = { t: 'RawInline', c: ['latex', '\\texttt{*x*}'] }
  const controls = para(span('north', emph(str('one'))), span('south', emph(str('two'))), space,
    emph(str('a')), str('/'), emph(str('b')), space, link, space, str('*literal*'), space, code, space, raw)
  const attached = note(para(str('Measured.')))
  const document = (first, longer, nested, coast) => ({ ...ast, blocks: [
    para(str('Observation'), note(first, nested)), longer, controls, coast,
  ] })
  const input = document(para(emph(str('ed.'), space, str('ref')), emph(str('.'))),
    para(emph(str('North')), emph(str('west')), emph(str('!')), space, emph(str('East'))),
    para(emph(str('Area'), space, strong(str('B')), space, str('range')), emph(str('.'))),
    para(emph(str('Coast'), attached), emph(str('line'))))
  const expected = document(para(emph(str('ed.'), space, str('ref.'))),
    para(emph(str('Northwest!')), space, emph(str('East'))),
    para(emph(str('Area'), space, strong(str('B')), space, str('range.'))),
    para(emph(str('Coast'), attached, str('line'))))
  assert.match(execFileSync('pandoc', ['--version'], { encoding: 'utf8' }), /^pandoc 3\.9\n/)
  const port = createNodePandocAstPort(config)
  try {
    const { document: writerInput } = snapshotPandocAst(input, budget)
    prepareWriterDocument(writerInput, new Map(), 'markdown')
    validateOwnedPandocAst(writerInput, budget)
    const result = await port.exportAst(writerInput, 'markdown', { budget })
    const readback = execFileSync('pandoc', ['--from=markdown-smart', '--to=json', '--fail-if-warnings'], { input: result.bytes })
    assert.deepEqual(JSON.parse(readback), expected, new TextDecoder().decode(result.bytes))
  } finally { await port.dispose() }
})

test('Markdown roundtrips leading-tab note paragraphs, attributed spans and genuine code', async () => {
  const { prepareWriterDocument } = await import('../../dist/projection-files.js')
  const { snapshotPandocAst, validateOwnedPandocAst } = await import('../../dist/pandoc/validate.js')
  const { createNodePandocAstPort } = await api()
  const str = c => ({ t: 'Str', c })
  const space = { t: 'Space' }
  const para = (...c) => ({ t: 'Para', c })
  const note = (...c) => ({ t: 'Note', c })
  const div = (attr, ...blocks) => ({ t: 'Div', c: [attr, blocks] })
  const span = (attr, ...inlines) => ({ t: 'Span', c: [attr, inlines] })
  const first = note(div(['', ['note-body'], []], para(str('\tSurvey'), space, span(['', ['term'], []], str('tides')))))
  const measured = span(['station', ['term'], [['unit', 'm']]], { t: 'Strong', c: [str('Measured&amp;copy;')] })
  const code = { t: 'Code', c: [['', [], []], 'a  &nbsp;'] }
  const sample = { t: 'CodeBlock', c: [['example', ['text'], []], '    [literal]{.term}\n  &copy;'] }
  const raw = { t: 'RawInline', c: ['latex', '\\texttt{&amp;}'] }
  const body = indent => note(div(['field', ['note-body'], [['kind', 'log']]],
    para(str(' \t\t [x](link)<tag>*y*&#9;|&#32;|&nbsp;|&copy;'), space, measured),
    para(...indent, span(['', ['place'], []], str('\tBank')), space, str('&amp;amp;|©|\u00a0')),
    para(str('    End'), space, code, space, raw), sample))
  const blocks = second => [para(str('North'), first), para(str('South'), second)]
  const input = { ...ast, blocks: blocks(body([space, str('\t'), space])) }
  const expected = { ...ast, blocks: blocks(body([str(' \t ')])) }
  assert.match(execFileSync('pandoc', ['--version'], { encoding: 'utf8' }), /^pandoc 3\.9\n/)
  const port = createNodePandocAstPort(config)
  try {
    const { document: writerInput } = snapshotPandocAst(input, budget)
    prepareWriterDocument(writerInput, new Map(), 'markdown')
    validateOwnedPandocAst(writerInput, budget)
    const result = await port.exportAst(writerInput, 'markdown', { budget })
    const readback = execFileSync('pandoc', ['--from=markdown-smart', '--to=json', '--fail-if-warnings'], { input: result.bytes })
    assert.deepEqual(JSON.parse(readback), expected)
  } finally { await port.dispose() }
})

test('Markdown roundtrips superscripted structural note calls and their complete bodies', async () => {
  const { prepareWriterDocument } = await import('../../dist/projection-files.js')
  const { createNodePandocAstPort } = await api()
  const str = c => ({ t: 'Str', c })
  const para = (...c) => ({ t: 'Para', c })
  const sup = (...c) => ({ t: 'Superscript', c })
  const note = (...c) => ({ t: 'Note', c })
  const strong = (...c) => ({ t: 'Strong', c })
  const span = (...children) => ({ t: 'Span', c: [['station', ['reading'], [['unit', 'm']]], children] })
  const coast = (...children) => ({ t: 'Span', c: [['coast', ['reading'], [['unit', 'm']]], children] })
  const gauge = { t: 'Link', c: [['', [], []], [str('Gauge')], ['https://example.org', '']] }
  const measured = note(para(str('Measured.')))
  const second = note(para(str('Area'), sup(str('2'))), para(str('Confirmed.')))
  const third = note(para(str('Third.')))
  const input = { ...ast, blocks: [
    para(str('Tides'), sup(measured)),
    para(str('Range'), sup(str('x'), span(str('a'), strong(second), str('b')), third, str('y'))),
    para(str('Coast'), sup(measured, coast(str('Height')), str('tail'))),
    para(str('Flow'), sup(measured, gauge)),
  ] }
  const expected = { ...ast, blocks: [
    para(str('Tides'), measured),
    para(str('Range'), sup(str('x')), span(sup(str('a')), strong(second), sup(str('b'))), third, sup(str('y'))),
    para(str('Coast'), measured, coast(sup(str('Height'))), sup(str('tail'))),
    para(str('Flow'), measured, sup(gauge)),
  ] }
  assert.match(execFileSync('pandoc', ['--version'], { encoding: 'utf8' }), /^pandoc 3\.9\n/)
  const port = createNodePandocAstPort(config)
  try {
    const writerInput = structuredClone(input)
    prepareWriterDocument(writerInput, new Map(), 'markdown')
    const result = await port.exportAst(writerInput, 'markdown', { budget })
    const readback = execFileSync('pandoc', ['--from=markdown-smart', '--to=json', '--fail-if-warnings'], { input: result.bytes })
    assert.deepEqual(JSON.parse(readback), expected)
  } finally { await port.dispose() }
})

test('Markdown preserves citation affix notes and rejects note calls the writer cannot encode', async () => {
  const { prepareWriterDocument } = await import('../../dist/projection-files.js')
  const { createNodePandocAstPort } = await api()
  const str = c => ({ t: 'Str', c })
  const note = text => ({ t: 'Note', c: [{ t: 'Para', c: [str(text)] }] })
  const sup = (...c) => ({ t: 'Superscript', c })
  const cite = (prefix, suffix, display) => ({ t: 'Cite', c: [[{
    citationId: 'station', citationPrefix: prefix, citationSuffix: suffix,
    citationMode: { t: 'NormalCitation' }, citationNoteNum: 0, citationHash: 0,
  }], display] })
  const doc = inline => ({ ...ast, blocks: [{ t: 'Para', c: [str('Tides'), inline] }] })
  const before = note('Before.'), after = note('After.')
  const port = createNodePandocAstPort(config)
  assert.match(execFileSync('pandoc', ['--version'], { encoding: 'utf8' }), /^pandoc 3\.9\n/)
  async function read(inline, leading = [str('Tides')]) {
    const input = { ...ast, blocks: [{ t: 'Para', c: [...leading, inline] }] }
    const result = await port.exportAst(input, 'markdown', { budget })
    const json = execFileSync('pandoc', ['--from=markdown-smart', '--to=json', '--fail-if-warnings'], { input: result.bytes })
    return JSON.parse(json).blocks[0].c
  }
  try {
    const display = cite([], [], [str('Station'), note('Measured.')])
    const affixes = cite([before], [after], [str('Station')])
    // A successful writer and warning-free reader can still discard the display
    // note, or parse a superscripted citation with affixes as an extra note.
    const lost = await read(display)
    assert.equal(lost[1].t, 'Cite')
    assert.equal(JSON.stringify(lost).includes('"Note"'), false)
    const spurious = await read(sup(affixes))
    assert.deepEqual(spurious.map(item => item.t), ['Str', 'Note', 'Str'])
    const bare = cite([], [], [str('Station')])
    assert.deepEqual((await read(sup(bare))).map(item => item.t), ['Str', 'Note', 'Str'])
    const transparent = { t: 'Span', c: [['', [], []], [bare]] }
    const author = cite([before], [after], [])
    author.c[0][0].citationMode.t = 'AuthorInText'
    for (const inline of [sup(display), sup(affixes), sup(bare), sup(before, bare), sup(str(''), transparent), author]) {
      assert.throws(() => prepareWriterDocument(doc(inline), new Map(), 'markdown'), code('unsupported_rule'))
    }
    const preceded = doc(sup(str('x'), bare))
    prepareWriterDocument(preceded, new Map(), 'markdown')
    const [, raised] = await read(preceded.blocks[0].c[1])
    assert.equal(raised.t, 'Superscript')
    assert.deepEqual(raised.c.map(item => item.t), ['Str', 'Cite'])
    const fallback = doc(sup({ t: 'Cite', c: [[], [str('x'), after]] }))
    prepareWriterDocument(fallback, new Map(), 'markdown')
    assert.deepEqual(await read(fallback.blocks[0].c[1]), [str('Tides'), sup(str('x')), after])
    for (const inline of [affixes, cite([sup(before)], [sup(after)], [str('Station')])]) {
      const prepared = doc(inline)
      prepareWriterDocument(prepared, new Map(), 'markdown')
      const output = await read(prepared.blocks[0].c[1])
      assert.deepEqual(output.map(item => item.t), ['Str', 'Cite'])
      const [[record], rendered] = output[1].c
      assert.equal(record.citationId, 'station')
      assert.deepEqual(record.citationPrefix, [before])
      assert.deepEqual(record.citationSuffix, [{ t: 'Space' }, after])
      assert.ok(rendered.every(item => item.t === 'Str' || item.t === 'Space'))
    }
    // The writer discards these fields before serializing the representable
    // note. Their unused spelling cannot turn it into a superscripted citation.
    const unused = { t: 'Emph', c: [sup(bare)] }
    for (const mode of ['NormalCitation', 'AuthorInText']) {
      const measured = note('Measured.')
      const outer = mode === 'NormalCitation' ? cite([], [measured], [unused]) : cite([unused], [measured], [])
      outer.c[0][0].citationMode.t = mode
      const input = doc(outer)
      prepareWriterDocument(input, new Map(), 'markdown')
      const output = await read(input.blocks[0].c[1], [])
      assert.deepEqual(output.map(item => item.t), ['Cite'])
      const [[record], rendered] = output[0].c
      assert.equal(record.citationMode.t, mode)
      assert.equal(record.citationId, 'station')
      assert.deepEqual(record.citationPrefix, [])
      assert.deepEqual(record.citationSuffix, mode === 'NormalCitation' ? [{ t: 'Space' }, measured] : [measured])
      assert.ok(rendered.every(item => item.t === 'Str' || item.t === 'Space'))
    }
  } finally { await port.dispose() }
})

test('same_ast_and_resources_as_browser', async () => {
  await api()
  const { projectBook } = await import('./fixtures/project-book.mjs')
  const prior = JSON.parse(await readFile('tests/fixtures/writers/expected.json'))
  const nodePackageFacts = {}
  const required = ['docx', 'docx-reference', 'odt-reference', 'markdown', 'epub']
  await projectBook(await book(), wasmPath, required, (out, key, input) => {
    assert.equal(out.receipt.modelHash, prior.nativeModelHash)
    assert.equal(out.receipt.math[0].tex, '\\frac{x}{2}')
    assert.equal(out.receipt.artifact.sha256, hash(out.bytes))
    if (key === 'markdown') assert.deepEqual(Object.fromEntries(Object.entries(out.files).map(([name, bytes]) => [name, { byteLength: bytes.length, sha256: hash(bytes) }])), prior.finalMarkdownSidecars)
    if (key === 'markdown') {
      const changed = Buffer.from(out.bytes).toString().replace('{#meridian}', '{#stale-id}')
      assert.equal(JSON.parse(execFileSync('python3',['tests/fixtures/writers/inspect_writer.py','markdown'],{input:changed})).heading,false)
    }
    nodePackageFacts[key] = { ...facts(out.bytes, key.split('-')[0]), input }
  })
  assert.deepEqual(nodePackageFacts, browserFacts)
})

test('projectDocument publishes a Markdown media directory through the Node writer', async () => {
  const { projectBook } = await import('./fixtures/project-book.mjs')
  const { finalMarkdownSidecars } = JSON.parse(await readFile('tests/fixtures/writers/expected.json'))
  const expected = Object.keys(finalMarkdownSidecars).map(name => 'media/' + name).sort()
  await projectBook(await book(), wasmPath, ['markdown-media'], (out, _, input) => {
    assert.deepEqual(Object.keys(out.files).sort(), expected)
    assert.deepEqual(Object.keys(input.files).sort(), Object.keys(finalMarkdownSidecars).sort())
    const seen = JSON.parse(execFileSync('python3', ['tests/fixtures/writers/inspect_writer.py', 'markdown'], { input: out.bytes }))
    assert.deepEqual(seen.imageRefs.sort(), expected)
    assert.deepEqual(out.receipt.artifact, { sha256: hash(out.bytes), byteLength: out.bytes.length })
    assert.deepEqual(out.receipt.media[0].locations, [])
    assert.equal(out.receipt.media[0].filename, null)
    assert.equal(out.receipt.media[0].location, null)
    for (const row of out.receipt.media.slice(1)) {
      assert.equal(row.location, row.filename)
      assert.deepEqual(row.locations, [row.filename])
      assert.deepEqual({ sha256: hash(out.files[row.filename]), byteLength: out.files[row.filename].length },
        finalMarkdownSidecars[row.filename.slice('media/'.length)])
    }
  })
})

test('Node writer rebases PNG, JPEG and reused TIFF sidecars while Office stays embedded', async t => {
  const { createNodeImageConversionPort } = await api()
  const { projectBook } = await import('./fixtures/project-book.mjs')
  const loaded = await book(true)
  const codec = createNodeImageConversionPort({ loadWasm: () => readFile('assets/images/magick.wasm') })
  t.after(() => codec.dispose())
  let conversions = 0
  const imageConversion = { convert(...args) { conversions++; return codec.convert(...args) } }
  const required = ['markdown', 'markdown-media', 'docx', 'docx-media', 'odt-reference', 'odt-reference-media']
  const inspection = (out, name) => JSON.parse(execFileSync('python3', [name, out.format], { input: out.bytes }))
  const baseline = {}
  await projectBook({ ...loaded, budget: { ...loaded.budget, maxFiles: 5 }, imageConversion }, wasmPath, required, (out, key, input) => {
    assert.deepEqual(out.receipt.artifact, { sha256: hash(out.bytes), byteLength: out.bytes.length })
    if (!key.endsWith('-media')) { baseline[key] = { out, input }; return }
    const before = baseline[key.slice(0, -'-media'.length)]
    const rows = out.receipt.media
    assert.deepEqual(out.receipt.options, before.out.receipt.options)
    assert.deepEqual(input.files, before.input.files)
    if (out.format !== 'markdown') {
      assert.deepEqual(out.files, {})
      assert.deepEqual(rows, before.out.receipt.media)
      const read = artifact => inspection(artifact, 'tests/fixtures/writers/inspect-repeated.py')
      const seen = read(out)
      assert.deepEqual(seen, read(before.out))
      assert.deepEqual(seen.drawingSha256.sort(), rows.map(row => row.sha256).sort())
      assert.deepEqual(inspection(out, 'tests/node/fixtures/package-facts.py'), inspection(before.out, 'tests/node/fixtures/package-facts.py'))
      return
    }
    assert.equal(rows.length, 5)
    assert.equal(Object.keys(out.files).length, 4)
    assert.notEqual(input.ast, before.input.ast)
    const seen = inspection(out, 'tests/fixtures/writers/inspect_writer.py')
    assert.deepEqual(seen.imageRefs.map(uri => uri.split('/').map(decodeURIComponent).join('/')), rows.map(row => row.filename))
    assert.deepEqual(seen.imageRefs, rows.map(row => row.filename))
    for (const [i, row] of rows.entries()) {
      const original = before.out.receipt.media[i]
      const filename = 'media/' + original.filename
      assert.match(filename, /^media\/r-[a-z0-9.]+\.(?:png|jpg)$/)
      assert.deepEqual(row, { ...original, filename, location: filename, locations: [filename] })
      assert.deepEqual(out.files[filename], before.out.files[original.filename])
      assert.equal(hash(out.files[filename]), row.sha256)
      assert.equal(out.files[filename].length, row.byteLength)
      if (!row.derivation) assert.equal(row.sha256, hash(Uint8Array.from(loaded.inputs.find(file => file.name === row.path).bytes)))
    }
    const photos = rows.filter(row => row.path.endsWith('/photo.png'))
    assert.equal(photos.length, 2)
    for (const values of [photos.map(row => row.origin.id), photos.map(row => row.sha256), photos.map(row => row.filename)])
      assert.equal(new Set(values).size, 2)
    const jpeg = rows.find(row => row.mediaType === 'image/jpeg')
    assert.equal(jpeg.path, 'Links/Épreuve %#.jpg')
    assert.equal(jpeg.originalReference, 'file:///Archive/Links/%C3%89preuve%20%25%23.jpg')
    const plates = rows.filter(row => row.derivation)
    assert.equal(plates.length, 2)
    assert.deepEqual(plates[0].derivation, plates[1].derivation)
    assert.equal(plates[0].filename, plates[1].filename)
    assert.notEqual(plates[0].placement, plates[1].placement)
    assert.equal(plates[0].sha256, '875cdaa72b55b2b509fb287e0e4de3908b9694f7f6d45b1e79b82ae1e25a0c30')
    assert.equal(plates[0].derivation.sourceSha256, hash(Uint8Array.from(loaded.inputs[1].bytes)))
  })
  assert.equal(conversions, required.length)
  for (const key of ['placeholders', 'empty']) {
    await projectBook({ ...loaded, inputs: loaded.mediaCases[key] }, wasmPath, ['markdown-media'], out => {
      assert.deepEqual(out.files, {})
      assert.deepEqual(inspection(out, 'tests/fixtures/writers/inspect_writer.py').imageRefs, [])
      assert.equal(out.receipt.media.length, key === 'empty' ? 0 : 5)
      for (const row of out.receipt.media) {
        assert.equal(row.disposition, 'placeholder')
        assert.equal(row.location, null)
        assert.equal(row.filename, null)
        assert.deepEqual(row.locations, [])
      }
    })
  }
})

test('node_worker_runs_the_idml_sdk', async () => {
  const { createNodeIdmlWorkerFactory } = await api()
  const { createIdmlClient } = await import('@spectral_labs/idmlflow')
  const { inputs, limits } = await book()
  const threads = [], observe = ({ worker }) => threads.push(worker)
  const spawned = channel('worker_threads')
  spawned.subscribe(observe)
  const client = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
  try {
    const id = (await client.open({ bytes: Uint8Array.from(inputs[0].bytes), manifest: [] })).value
    const result = await client.inspect(id, {})
    assert.equal(result.versions.protocolVersion, 1)
    assert.ok(result.value.sourceIds.length > 0)
    await client.release(id)
    const signal = new AbortController()
    await assert.rejects(client.open({ bytes: Uint8Array.from(inputs[0].bytes), manifest: [] }, {
      signal: signal.signal, onProgress: () => signal.abort(),
    }), { name: 'AbortError' })
    assert.equal(threads[0].threadId, -1, 'cancel joined the first real thread')
    await client.open({ bytes: Uint8Array.from(inputs[0].bytes), manifest: [] })
  } finally { spawned.unsubscribe(observe); await client.dispose() }
  assert.equal(threads.length, 2)
  assert.equal(threads[1].threadId, -1, 'dispose joined the replacement thread')
})

test('wrong_wasm_hash_fails_closed', async t => {
  const { createNodePandocAstPort } = await api()
  const filename = join(await temporary(t), 'separate.wasm')
  const port = createNodePandocAstPort({ ...config, pandocWasmPath: filename })
  try {
    await assert.rejects(port.exportAst(ast, 'markdown', { budget }), code('resource_missing'))
    await cp(wasmPath, filename)
    const fd = await open(filename, 'r+')
    try { await fd.write(Uint8Array.of(255), 0, 1, 0) } finally { await fd.close() }
    await assert.rejects(port.exportAst(ast, 'markdown', { budget }),
      { diagnostic: { code: 'asset_integrity', phase: 'pandoc.load', part: 'pandoc.wasm', severity: 'error',
        locator: null, message: 'pandoc.wasm differs from manifest' } })
  } finally { await port.dispose() }
})

test('abort_waits_for_child_exit', async () => {
  const { createNodePandocAstPort } = await api()
  const port = createNodePandocAstPort({ ...config, timeoutMs: Number.MAX_SAFE_INTEGER })
  const controller = new AbortController()
  const events = [], children = []
  const observe = ({ process: child }) => child.once('spawn', () => {
    if (!child.spawnargs.some(arg => arg.endsWith('/pandoc-child.js'))) return
    children.push(child)
    child.stdio[3].once('data', () => controller.abort())
    child.once('exit', () => events.push('child-exit'))
  })
  const spawned = channel('child_process')
  spawned.subscribe(observe)
  try {
    await assert.rejects(port.exportAst(ast, 'markdown', { budget, signal: controller.signal }), error => error.name === 'AbortError' && code('cancelled')(error))
    events.push('abort-rejected')
    assert.deepEqual(events.slice(-2), ['child-exit', 'abort-rejected'])
    assert.equal(children.length, 1)
    assert.ok(children[0].stdout.closed && children[0].stderr.closed)
    await assert.rejects(port.exportAst(ast, 'markdown', { budget, signal: controller.signal }), { name: 'AbortError' })
    assert.equal(children.length, 1)
    const result = await port.exportAst(ast, 'markdown', { budget })
    assert.equal(result.runtimeVersion, '3.9')
    assert.equal(result.bytes.byteOffset, 0)
    assert.equal(result.bytes.buffer.byteLength, result.bytes.byteLength)
    assert.equal(new TextDecoder().decode(result.bytes), 'Tides\n')
  } finally { spawned.unsubscribe(observe); await port.dispose() }
})

test('node_reuses_ast_resource_and_profile_refusals', async () => {
  const { createNodePandocAstPort } = await api()
  for (const opts of [{timeoutMs: Infinity}, {budget: {...budget,maxRssBytes: 0}}, {pandocWasmPath: ''}]) assert.throws(() => createNodePandocAstPort({...config, ...opts}), code('invalid_contract'))
  const port = createNodePandocAstPort(config)
  try {
    await assert.rejects(port.exportAst({ ...ast, blocks: [{t:'Invented'}] }, 'docx', { budget }), code('invalid_contract'))
    const image = { t:'Image', c:[['',[],[]],[],['missing.png','']] }
    await assert.rejects(port.exportAst({...ast, blocks:[{ t:'Para', c:[image] }]}, 'docx', {budget}), code('resource_missing'))
    await assert.rejects(port.exportAst(ast, 'docx', {budget, files: {'../s.png': Uint8Array.of(1)}}), code('invalid_contract'))
    await assert.rejects(port.exportAst(ast,'markdown',{budget:{...budget,maxInputBytes:4}}),code('limit_exceeded'))
    await assert.rejects(port.exportAst(ast,'markdown',{budget:{...budget,maxOutputBytes:2}}),code('limit_exceeded'))
    const equation = {sourceId:'Story/Math',mode:'inline',mathml:'<math><mi>x</mi></math>'}
    await assert.rejects(port.convertMathMl({...equation, mathmlSha256:'0'.repeat(64)}), error => {
      assert.deepEqual([error.diagnostic.code,error.diagnostic.phase,error.diagnostic.part],
        ['asset_integrity','pandoc.math','Story/Math'])
      return true
    })
    assert.equal((await port.convertMathMl({...equation, mathmlSha256:hash(equation.mathml)})).tex, 'x')
    assert.equal((await port.convertMathMl({...equation, mathml:'<p>fallback</p>',mathmlSha256:hash('<p>fallback</p>')})).status,'unsupported')
    const reference = await port.exportAst(ast,'docx',{budget})
    await assert.rejects(port.exportAst(ast,'docx',{budget:{...budget,maxOutputBytes:10},referenceDoc:{filename:'good.docx',bytes:reference.bytes}}),
      error => {
        assert.deepEqual([error.diagnostic.code,error.diagnostic.part],['limit_exceeded','output.docx'])
        return true
      })
  } finally { await port.dispose() }
  await assert.rejects(port.exportAst(ast, 'docx', {budget}), code('port_disposed'))
})

test('installed_node_port_needs_only_explicit_verified_asset', async t => {
  await api()
  const consumer = await temporary(t)
  const archive = execFileSync('pnpm', ['pack', '--pack-destination', consumer], { encoding: 'utf8' }).trim().split('\n').at(-1)
  await writeFile(join(consumer, 'package.json'), JSON.stringify({type:'module', private:true, dependencies:{'@spectral_labs/idmlflow':'file:'+join(consumer, archive.split('/').at(-1))}}))
  execFileSync('pnpm', ['install', '--ignore-scripts', '--prefer-offline'], { cwd:consumer, stdio:'pipe' })
  await cp(new URL('./fixtures/project-book.mjs',import.meta.url),join(consumer,'project-book.mjs'))
  await writeFile(join(consumer,'fixture.json'), JSON.stringify(await book()))
  const separate = join(consumer,'external-verified.bin')
  await cp(wasmPath,separate)
  assert.equal(hash(await readFile(separate)), '28b8957656c10114bc34e63978503b06be7404c92129fef9299782fd1829eef8')
  await cp(new URL('./fixtures/installed.mjs', import.meta.url), join(consumer, 'run.mjs'))
  execFileSync(process.execPath,['run.mjs',separate], { cwd:consumer, stdio:'pipe' })
  assert.deepEqual({ ...facts(await readFile(join(consumer,'actual.docx')), 'docx'), input:JSON.parse(await readFile(join(consumer,'actual-input.json'))) }, browserFacts['docx-reference'])
})

test('Linux RSS distinguishes a released memory map from an invalid live reading', async () => {
  const { linuxOwnedRss } = await import('../../dist/node/pandoc-supervisor.js')
  const pid = 32
  const identity = `State:\tR (running)\nPid:\t${pid}\nPPid:\t${process.pid}\n`
  assert.equal(linuxOwnedRss(pid, identity), undefined)
  assert.equal(linuxOwnedRss(pid, identity + 'VmRSS:\t 20 kB\nVmHWM:\t 24 kB\n'), 24 * 1024)
  for (const partial of ['VmSize:\t 28 kB\n', 'VmRSS:\t 20 kB\n', 'VmHWM:\t 24 kB\n', 'VmRSS:\t corrupt\n']) {
    assert.throws(() => linuxOwnedRss(pid, identity + partial), code('worker_failed'))
  }
  assert.throws(() => linuxOwnedRss(pid + 1, identity), code('worker_failed'))
  assert.throws(() => linuxOwnedRss(pid, identity.replace('PPid:\t' + process.pid, 'PPid:\t0')), code('worker_failed'))
})

test('supervised children join on finite budgets, abnormal exit and telemetry failure', async t => {
  await api()
  const { supervise, sampleOwnedRss, linuxOwnedRss } = await import('../../dist/node/pandoc-supervisor.js')
  const released = pid => linuxOwnedRss(pid, `State:\tR (running)\nPid:\t${pid}\nPPid:\t${process.pid}\n`)
  async function run(mode, { maxOutputBytes = 8, maxRssBytes = budget.maxRssBytes, readRss = sampleOwnedRss, timeoutMs = 5000, execPath = process.execPath, onChild = () => {} } = {}) {
    const child = fork(new URL('./fixtures/stall.mjs', import.meta.url), [mode], { execPath, execArgv: [], stdio:['pipe','pipe','pipe','pipe','ipc'] })
    onChild(child)
    let closed = false
    child.once('close', () => { closed = true })
    const job = { kind: 'export', format: 'markdown', input: new Uint8Array(), files: new Map(), budget: { ...budget, maxOutputBytes } }
    try { return await supervise(child, { job, wasm: new Uint8Array(), maxRssBytes }, new AbortController().signal, performance.now() + timeoutMs, readRss) }
    finally { assert.equal(closed, true, 'public settlement requires child close') }
  }
  const measured = []
  await assert.rejects(run('stall', {maxRssBytes:1, readRss:async pid => {
    const started = performance.now(); const bytes = await sampleOwnedRss(pid)
    measured.push({ bytes, durationMs:performance.now() - started }); return bytes
  }}), code('limit_exceeded'))
  assert.ok(measured[0].bytes > 1024)
  t.diagnostic(`Live RSS on ${process.platform}: ${JSON.stringify(measured)}`)
  await assert.rejects(run('stall', {readRss:async()=>{ throw Error('unavailable') }}), code('worker_failed'))
  await assert.rejects(run('stall',{ timeoutMs:150 }), error => code('limit_exceeded')(error) && /deadline|timeout/i.test(error.message))
  await assert.rejects(run('peak'), code('limit_exceeded'))
  await assert.rejects(run('extra'), code('worker_failed'))
  await assert.rejects(run('truncated'), code('worker_failed'))
  await assert.rejects(run('unexpected'), code('worker_failed'))
  await assert.rejects(run('missing-peak'), code('worker_failed'))
  await assert.rejects(run('nonzero'), code('worker_failed'))
  await assert.rejects(run('missing', {execPath:'/nonexistent-idmlflow-node'}), code('worker_failed'))
  let finishChild, terminal = false, missedAtExit = false
  await run('exit-race', {
    onChild(child) { finishChild = () => child.send('finish'); child.on('message', msg => { if (msg.terminal) terminal = true }) },
    async readRss(pid) {
      if (!terminal) return sampleOwnedRss(pid)
      missedAtExit = true; finishChild(); return released(pid)
    },
  })
  assert.equal(missedAtExit, true)
  let samples = 0
  await assert.rejects(run('stall', {readRss:pid => ++samples === 1 ? sampleOwnedRss(pid) : Promise.resolve(released(pid))}), code('worker_failed'))
  await assert.rejects(run('stall', {readRss:async pid => released(pid)}), code('worker_failed'))
  assert.deepEqual((await run('stdio', {maxOutputBytes:4})).bytes, Uint8Array.of(120))
  await assert.rejects(run('stdio', {maxOutputBytes:3}), code('limit_exceeded'))
  assert.equal((await run('oversized', {maxOutputBytes:5})).stderr, 'éé')
  await assert.rejects(run('oversized',{maxOutputBytes:4}), code('limit_exceeded'))
})

test('real reactor reports live RSS cadence, peak and a joined independent conversion', async t => {
  await api()
  const { supervise, sampleOwnedRss } = await import('../../dist/node/pandoc-supervisor.js')
  const wasm = new Uint8Array(await readFile(wasmPath))
  const request = { wasm, maxRssBytes:budget.maxRssBytes, job:{ kind:'export', format:'markdown', input:new TextEncoder().encode(JSON.stringify(ast)), files:new Map(), budget } }
  const measurements = []
  let peak = 0
  const child = spawn(process.execPath, [fileURLToPath(new URL('../../dist/node/pandoc-child.js',import.meta.url)),String(budget.maxInputBytes)], {
    stdio:['pipe','pipe','pipe','pipe'], env:{},
  })
  const trace = new PassThrough()
  child.stdio[3].on('data', data=>trace.write(data)).once('end',()=>trace.end())
  const { readFrames } = await import('../../dist/node/pandoc-frames.js')
  const peaks = (async () => {
    for await (const frame of readFrames(trace,budget.maxOutputBytes,2)) if (frame.metadata.peakRssBytes) peak = frame.metadata.peakRssBytes
  })()
  const result = await supervise(child, request, new AbortController().signal, performance.now()+30000, async pid => {
    const start = performance.now(), bytes = await sampleOwnedRss(pid)
    if (bytes) measurements.push({ start, bytes, duration:performance.now()-start })
    return bytes
  })
  assert.equal(result.runtimeVersion, '3.9')
  assert.equal(new TextDecoder().decode(result.bytes), 'Tides\n')
  await peaks
  assert.ok(peak > 0 && peak <= budget.maxRssBytes)
  assert.ok(measurements.length >= 2)
  assert.ok(child.stdout.closed && child.stderr.closed && child.exitCode === 0)
  const gaps = measurements.slice(1).map(({start},i) => start-measurements[i].start)
  t.diagnostic(JSON.stringify({ platform:process.platform, samples:measurements.length, peakRssBytes:peak,
    maxLiveRssBytes:Math.max(...measurements.map(m=>m.bytes)), longestIntervalMs:Math.max(...gaps),
    maxSamplerMs:Math.max(...measurements.map(m=>m.duration)) }))
  const count = measurements.length
  await new Promise(resolve => setTimeout(resolve, 55))
  assert.equal(measurements.length, count, 'sampler retired after close')
})

test('repeated logos and scalar metadata match browser readback in Office and EPUB', async () => {
  const { createNodeIdmlWorkerFactory, createNodePandocAstPort } = await api()
  const { createIdmlClient, projectDocument } = await import('@spectral_labs/idmlflow')
  const { limits } = await book()
  const data = execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '2'])
  const expected = JSON.parse(await readFile('tests/fixtures/writers/repeated-expected.json'))
  const client = createIdmlClient({ limits, workerFactory:createNodeIdmlWorkerFactory() })
  const port = createNodePandocAstPort(config)
  const scalar = value => ({ kind:'MetaString', value })
  try {
    const doc = (await client.open({ bytes:Uint8Array.from(data), manifest:[] })).value
    const ed = (await client.buildEditorial(doc, {})).value
    const mapped = (await client.applyMapping(ed, {name:'Body', rules:[{source:{category:'paragraph',name:'Body'},target:{kind:'Para'}}]})).value
    for (const format of ['docx','odt','epub']) {
      let filenames
      const observed = {...port, exportAst(ast, format, opts) { filenames = Object.keys(opts.files); return port.exportAst(ast, format, opts) }}
      const metadata = {title:scalar('Register of tides'),lang:scalar('fr')}
      if (format !== 'epub') metadata['archive-shelf-mark'] = scalar('Rare books 42')
      const out = await projectDocument(client,mapped,{ format,metadata },observed,{read:assert.fail},{budget})
      const actual = JSON.parse(execFileSync('python3',['tests/fixtures/writers/inspect-repeated.py',format],{input:out.bytes}))
      const facts = expected.find(row=>row.file === 'repeated.'+format)
      assert.deepEqual({ title:actual.title,language:actual.language,shelfmark:actual.shelfmark }, facts.metadata)
      assert.deepEqual(actual.drawingSha256,facts.drawingSha256)
      assert.deepEqual(actual.drawingPaths,facts.drawingPaths)
      assert.deepEqual(filenames,facts.mountedFiles)
      assert.equal(new Set(out.receipt.media.map(m=>m.origin.id)).size, 2)
      assert.equal(new Set(out.receipt.media.map(m=>m.placement)).size, 2)
    }
  } finally { await port.dispose(); await client.dispose() }
})

test('disposing one port joins its active child, drops a queued call and leaves the other port usable', async () => {
  const { createNodePandocAstPort } = await api()
  const owned = createNodePandocAstPort(config), independent = createNodePandocAstPort(config)
  const spawned = channel('child_process')
  let ready
  const firstChild = new Promise(resolve => { ready = resolve })
  const observe = ({ process: child }) => child.once('spawn', () => {
    if (child.spawnargs.some(arg => arg.endsWith('/pandoc-child.js'))) ready(child)
  })
  spawned.subscribe(observe)
  try {
    const active = assert.rejects(owned.exportAst(ast, 'docx', { budget }), { name: 'AbortError' })
    const child = await firstChild
    const queued = assert.rejects(owned.exportAst(ast, 'docx', { budget }), { name: 'AbortError' })
    const other = independent.exportAst(ast, 'markdown', { budget })
    await Promise.all([owned.dispose(), owned.dispose(), active, queued])
    assert.ok(child.stdout.closed && child.stderr.closed && child.signalCode === 'SIGKILL')
    assert.equal(new TextDecoder().decode((await other).bytes), 'Tides\n')
  } finally { spawned.unsubscribe(observe); await independent.dispose(); await owned.dispose() }
})

test('Unicode request, result and diagnostic frames have exact bounded bytes in both directions', async () => {
  const wire = await import('../../dist/node/pandoc-frames.js').catch(e => e.code === 'ERR_MODULE_NOT_FOUND' ? {} : Promise.reject(e))
  assert.equal(typeof wire.encodeFrame, 'function', 'explicit binary framing is required')
  const { encodeRequest, decodeRequest, encodeOutcome, decodeOutcome, controlBytes } = await import('../../dist/node/pandoc-protocol.js')
  const name = 'Édition 東京 — atlas.png', sample = 'Cartographie 東京 🟠', textBytes = Buffer.byteLength(sample)
  const job = {kind:'export', format:'markdown', files:new Map([[name, Uint8Array.of(1)]]), input:Uint8Array.of(2), budget:{...budget,maxOutputBytes:textBytes+1}}
  const req = {job,wasm:Uint8Array.of(3),maxRssBytes:budget.maxRssBytes}
  const result = {ok:true,result:{bytes:Uint8Array.of(4),stderr:sample,mimeType:'text/markdown',runtimeVersion:'3.9'}}
  const error = {ok:false,error:{code:'conversion_failed',phase:'pandoc.export',message:sample,part:name,severity:'error',locator:null}}
  async function roundTrip(frame, dataCap) {
    const pipe = new PassThrough(), received = []
    pipe.on('data', bytes=>received.push(bytes))
    await wire.writeFrame(pipe,frame); pipe.end()
    const bytes = Buffer.concat(received)
    assert.equal(bytes.length, frame.byteLength)
    assert.ok(bytes.length<=controlBytes+dataCap)
    const read = []
    for await (const message of wire.readFrames(Readable.from([bytes.subarray(0,3),bytes.subarray(3)]),dataCap)) read.push(message)
    assert.equal(read.length,1)
    return read[0]
  }
  const requestFrame = encodeRequest(req)
  assert.deepEqual(decodeRequest(await roundTrip(requestFrame,3),1).job.files.get(name), Uint8Array.of(1))
  const outcome = decodeOutcome(await roundTrip(encodeOutcome(result,job),textBytes+1),job)
  assert.equal(outcome.result.stderr,sample)
  assert.deepEqual(decodeOutcome(await roundTrip(encodeOutcome(error,job),0),job),error)
})

// Both operations are deliberately held before conversion. Cancellation must
// wake them through the signal dependency even when a peer consumes the event.
function sharedCancellation() {
  const controller = new AbortController()
  controller.signal.addEventListener('abort', event => event.stopImmediatePropagation(), { once:true })
  return controller
}
async function requireWake(promise) {
  let timer
  try { return await Promise.race([promise, new Promise((_,reject) => {
    timer = setTimeout(() => reject(new Error('Held operation failed to wake on cancellation')),2000)
  })]) } finally { clearTimeout(timer) }
}
test('shared cancellation joins a Pandoc child held before conversion', async () => {
  const { createNodePandocAstPort } = await api()
  const port = createNodePandocAstPort(config), owner = sharedCancellation()
  let held, processHandle
  const requestHeld = new Promise(resolve => { held = resolve })
  const spawned = channel('child_process')
  const observe = ({process:child}) => child.once('spawn', () => {
    if (!child.spawnargs.some(arg => arg.endsWith('/pandoc-child.js'))) return
    processHandle = child
    child.stdin.cork()
    const write = child.stdin.write.bind(child.stdin)
    child.stdin.write = (...args) => { held(); return write(...args) }
  })
  spawned.subscribe(observe)
  try {
    const aborted = assert.rejects(port.exportAst(ast,'markdown',{budget,signal:owner.signal}),{name:'AbortError'})
    await requireWake(requestHeld)
    owner.abort()
    await requireWake(aborted)
    assert.equal(processHandle.signalCode,'SIGKILL')
    assert.ok(processHandle.stdin.closed && processHandle.stdout.closed && processHandle.stderr.closed && processHandle.stdio[3].closed)
  } finally { spawned.unsubscribe(observe); await port.dispose() }
})

test('shared cancellation joins an IDML thread held at its initialization checkpoint', async () => {
  const { createNodeIdmlWorkerFactory } = await api()
  const { createIdmlClient } = await import('@spectral_labs/idmlflow')
  const { limits } = await book(), factory = createNodeIdmlWorkerFactory(), owner = sharedCancellation()
  let held, thread
  const checkpoint = new Promise(resolve => { held = resolve })
  const spawned = channel('worker_threads'), observe = event => { thread = event.worker }
  spawned.subscribe(observe)
  const client = createIdmlClient({limits,workerFactory() {
    const worker = factory(), post = worker.postMessage.bind(worker)
    worker.postMessage = (message, transfer) => {
      if (message.kind === 'continue') held()
      else post(message, transfer)
    }
    return worker
  }})
  try {
    const aborted = assert.rejects(client.open({bytes:new Uint8Array(),manifest:[]},{signal:owner.signal}),{name:'AbortError'})
    await requireWake(checkpoint)
    owner.abort()
    await requireWake(aborted)
    assert.equal(thread.threadId,-1)
  } finally { spawned.unsubscribe(observe); await client.dispose() }
})

test('the entire reply stream shares one payload and control allowance', async () => {
  const { encodeFrame, readFrames, controlBytes } = await import('../../dist/node/pandoc-frames.js')
  const first = encodeFrame({text:'a'.repeat(controlBytes - 40)},[Uint8Array.of(1)],1)
  const second = encodeFrame({peakRssBytes:1024},[],0)
  async function consume(frames, allowance) {
    for await (const _ of readFrames(Readable.from(frames.flatMap(frame=>frame.parts)),allowance,2)) { /* drain */ }
  }
  await assert.rejects(consume([first,second],1), code('limit_exceeded'))
  const single = encodeFrame({},[Uint8Array.of(1)],1)
  await assert.rejects(consume([single,single],1), code('limit_exceeded'))
})

test('owned OS pipes carry the measured Unicode request, result and error frames', async t => {
  const { encodeRequest, decodeOutcome, controlBytes } = await import('../../dist/node/pandoc-protocol.js')
  const { readFrames, writeFrame } = await import('../../dist/node/pandoc-frames.js')
  const filename = 'Édition 2026 '.repeat(1400) + '東京.png', text = 'Tides — marées 東京. '.repeat(950)
  const input = new TextEncoder().encode(text), outputCap = input.length + 1
  const job = { kind:'export', format:'markdown', input, files:new Map([[filename,Uint8Array.of(1)]]),
    budget:{...budget,maxInputBytes:input.length+1,maxOutputBytes:outputCap} }
  const request = encodeRequest({job,wasm:Uint8Array.of(0),maxRssBytes:budget.maxRssBytes})
  for (const mode of ['result','diagnostic']) {
    const child = spawn(process.execPath,[fileURLToPath(new URL('./fixtures/frame-peer.mjs',import.meta.url)),mode],{stdio:['pipe','pipe','pipe','pipe']})
    const closed = new Promise(resolve=>child.once('close',resolve)), report = []
    let responseBytes = 0
    child.stdout.on('data',bytes=>report.push(bytes)); child.stderr.resume()
    child.stdio[3].on('data',bytes=>{ responseBytes+=bytes.length })
    const received = (async () => {
      const frames = []
      for await (const frame of readFrames(child.stdio[3],outputCap)) frames.push(decodeOutcome(frame,job))
      return frames
    })()
    try {
      await writeFrame(child.stdin,request); child.stdin.end()
      const [reply] = await received
      assert.equal(await closed,0)
      const measured = JSON.parse(Buffer.concat(report))
      assert.deepEqual(measured,{incoming:request.byteLength,outgoing:responseBytes})
      assert.ok(measured.incoming <= controlBytes + 1 + job.budget.maxInputBytes)
      if (mode === 'diagnostic') { assert.equal(reply.error.message,text); assert.equal(reply.error.part,filename); assert.ok(responseBytes <= controlBytes) }
      else { assert.equal(reply.result.stderr,text); assert.ok(responseBytes <= outputCap + controlBytes) }
      t.diagnostic(`${mode} request ${measured.incoming} bytes, response ${responseBytes} bytes; filename ${Buffer.byteLength(filename)} and text ${input.length} UTF-8 bytes`)
    } finally { if (child.exitCode === null) child.kill('SIGKILL'); await closed }
  }
})

test('receiver refuses an oversized declaration from its header alone', async () => {
  const { readFrames } = await import('../../dist/node/pandoc-frames.js')
  const prefix = Buffer.alloc(12)
  prefix.writeBigUInt64BE(1000n); prefix.writeUInt32BE(2,8)
  await assert.rejects(readFrames(Readable.from([prefix]),8).next(),code('limit_exceeded'))
})

test('the private helper witnesses each real sampler and joins it before returning', async t => {
  const { createSupervisedPort } = await import('../../dist/node/pandoc-ast-port.js')
  const marker = await open(join(await temporary(t), 'lifetime'), 'w')
  const port = createSupervisedPort(config, marker.fd)
  const starts = [], closes = []
  const observe = ({ process: child }) => child.once('spawn', () => {
    if (child.spawnfile !== '/bin/ps') return
    starts.push(child)
    child.once('close', () => closes.push(child))
  })
  const events = channel('child_process')
  events.subscribe(observe)
  try {
    await port.exportAst(ast, 'markdown', { budget })
    if (process.platform === 'darwin') {
      assert.ok(starts.length > 0)
      assert.ok(starts.every(child => child.stdio.length === 5), 'sampler must inherit private fd4')
      assert.deepEqual(closes, starts)
    } else assert.equal(starts.length, 0)
  } finally {
    events.unsubscribe(observe)
    await port.dispose()
    await marker.close()
  }
})

test('Pandoc heading image has independent chapter and navigation paths', async () => {
  const {createNodePandocAstPort} = await api()
  const {verifyPackage} = await import('../../dist/projection-files.js')
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=','base64')
  const image = {t:'Image',c:[['',[],[]],[{t:'Str',c:'logo'}],['logo.png','']]}
  const doc = {...ast,blocks:[{t:'Header',c:[1,['map',[],[]],[{t:'Str',c:'Map'},{t:'Space'},image]]},...ast.blocks]}
  const port = createNodePandocAstPort(config)
  try {
    const result = await port.exportAst(doc,'epub',{budget,files:{'logo.png':png}})
    const inspect = `import io,json,posixpath,sys,zipfile,xml.etree.ElementTree as ET
with zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read())) as z:
 rows={}
 for part in ['EPUB/nav.xhtml','EPUB/text/ch001.xhtml']:
  img=next(ET.fromstring(z.read(part)).iter('{http://www.w3.org/1999/xhtml}img'))
  path=posixpath.normpath(posixpath.join(posixpath.dirname(part),img.attrib['src']))
  rows[part]={'path':path,'present':path in z.namelist()}
 print(json.dumps(rows))`
    const rows = JSON.parse(execFileSync('python3',['-c',inspect],{input:result.bytes}))
    assert.deepEqual(rows,{'EPUB/nav.xhtml':{path:'media/file0.png',present:false},'EPUB/text/ch001.xhtml':{path:'EPUB/media/file0.png',present:true}})
    const media = [{filename:'logo.png',originalPath:'Links/logo.png',sha256:hash(png),placement:1}]
    await assert.rejects(verifyPackage(result.bytes,'epub',media,new Map(),budget,new AbortController().signal), error => {
      const {code,phase,part,message} = error.diagnostic
      assert.deepEqual([code,phase,part],['conversion_failed','pandoc.export','Links/logo.png'])
      assert.ok(message.includes('EPUB/nav.xhtml'))
      return true
    })
  } finally {await port.dispose()}
})

test('Markdown omits empty paragraphs and figure captions across chapter and book exports', async t => {
  const { collectAssembly, composeDocument, createIdmlClient, projectDocument, runtimeProfiles } =
    await import('@spectral_labs/idmlflow')
  const { createNodeIdmlWorkerFactory, createNodePandocAstPort } = await api()
  const limits = runtimeProfiles.cli.engine
  const native = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
  const writer = createNodePandocAstPort(config)
  t.after(async () => { await writer.dispose(); await native.dispose() })

  const para = (...c) => ({ t: 'Para', c })
  const str = c => ({ t: 'Str', c })
  const div = (role, ...blocks) => ({ t: 'Div', c: [['', [role], []], blocks] })
  const client = {
    ...native,
    async toPandoc(...args) {
      const result = await native.toPandoc(...args)
      const projection = result.value
      const image = projection.ast.blocks[0].c.find(inline => inline.t === 'Image')
      assert.equal(image.c[0][0], 'glyph')
      image.c[0][0] = ''
      // Add a figure cross-reference at the AST boundary, using the native media path and receipt.
      const blocks = [
        para(),
        para({ t: 'Space' }, str('\t \n'), { t: 'SoftBreak' }, { t: 'LineBreak' }),
        div('custom-empty-role', para({ t: 'Emph', c: [str(' ')] })),
        { t: 'Figure', c: [['plate', [], []], [[str(' ')], [div('figure-caption', para())]], [{ t: 'Plain', c: [image] }]] },
        div('figure-caption', para(str('Printed caption'))),
        para({ t: 'Link', c: [['', [], []], [str('See plate')], ['#plate', '']] }),
        para({ t: 'Span', c: [['only-anchor', [], []], []] }),
        para({ t: 'Span', c: [['', [], [['data-idml-tag', 'marker']]], []] }),
        para({ t: 'Note', c: [para(str('Retained note'))] }),
      ]
      return { ...result, value: { ...projection, ast: { ...projection.ast, blocks } } }
    },
  }
  const pendingParagraphs = []
  const port = { ...writer, exportAst(document, ...args) {
    pendingParagraphs.push(document.blocks.filter(block => block.t === 'Para').map(block => block.c[0]?.t))
    assert.ok(document.blocks.filter(block => block.t === 'Figure').every(block =>
      block.c[1][0] === null && block.c[1][1].length === 0))
    return writer.exportAst(document, ...args)
  } }
  const bytes = execFileSync('python3', ['tests/fixtures/synthetic/pandoc/projection.py', 'pandoc-projection-inline-image'])
  const chapter = name => [{ relativePath: name + '.idml', file: new Blob([bytes]) }]
  const chapters = [chapter('First'), chapter('Second')]
  const mapping = { rules: [] }
  const target = { format: 'markdown', markdownMediaDirectory: 'media' }
  function assertMarkdown(result, chapters, media) {
    const markdown = new TextDecoder().decode(result.bytes)
    const images = [...markdown.matchAll(/^!\[[^\]]*\]\((media\/[^)]+)\)\{#([^\s}]+)[^}]*\}$/gm)]
    const references = [...markdown.matchAll(/\[See plate\]\(#([^)]+)\)/g)]
    assert.equal(images.length, chapters, markdown)
    assert.deepEqual(images.map(image => image[2]), references.map(reference => reference[1]))
    assert.equal(new Set(images.map(image => image[2])).size, chapters)
    assert.doesNotMatch(markdown, /custom-empty-role|^::: figure-caption\s*\n:::/m)
    assert.equal([...markdown.matchAll(/Printed caption/g)].length, chapters)
    assert.equal([...markdown.matchAll(/Retained note/g)].length, chapters)
    assert.equal([...markdown.matchAll(/data-idml-tag="marker"/g)].length, chapters)
    assert.equal([...markdown.matchAll(/\[\]\{#[^}]+\}/g)].length, chapters)
    assert.deepEqual(Object.keys(result.files).sort(), [...new Set(images.map(image => image[1]))].sort())
    assert.equal(media.length, chapters)
    for (const row of media) {
      assert.equal(row.sha256, hash(result.files[row.filename]))
      assert.equal(row.byteLength, result.files[row.filename].length)
    }
    assert.deepEqual(result.receipt.artifact, { sha256: hash(result.bytes), byteLength: result.bytes.length })
    assert.deepEqual(pendingParagraphs.shift(), Array.from({ length: chapters }, () => ['Link', 'Span', 'Span', 'Note']).flat())
  }

  for (const files of chapters) {
    const assembly = await collectAssembly(files, { limits })
    let document
    try {
      const [member] = assembly.documents
      const input = await member.openInput()
      try { document = (await native.open(input)).value }
      finally { input.release() }
      const editorial = (await native.buildEditorial(document, {})).value
      const mapped = (await native.applyMapping(editorial, mapping)).value
      const output = await projectDocument(client, mapped, { format: 'markdown' }, port, member.resourceHost,
        { budget, markdownMediaDirectory: 'media' })
      assertMarkdown(output, 1, output.receipt.media)
      assert.match(new TextDecoder().decode(output.bytes), /\{#plate(?:\s|\})/)
    } finally {
      if (document) await native.release(document)
      assembly.dispose()
      await assembly.whenReadsSettled()
    }
  }

  const book = await composeDocument(client, {
    occurrences: chapters.map((files, index) => ({ id: String(index + 1), mapping, source: { files } })),
    order: { source: 'manual', modifiedByUser: false }, referencePolicy: 'keep-text', target,
  }, port, { budget })
  assertMarkdown(book, 2, book.receipt.occurrences.flatMap(chapter => chapter.media))
})
