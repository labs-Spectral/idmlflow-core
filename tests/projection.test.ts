import { expect, test, vi } from 'vitest'
import * as sdk from '../src/index.js'
import { installIdmlWorker } from '../src/worker/runtime.js'
import type { PandocAstPort } from '../src/pandoc/port.js'
import { TestWorker, wasm } from './fixtures/blocking-engine.js'
import { bookFiles, budget, limits, mapping } from './fixtures/projection-book.js'

async function book(endnote = false) {
  const source = await sdk.collectAssembly(bookFiles(endnote).map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) })), { limits })
  const client = sdk.createIdmlClient({
    limits, workerFactory() {
      const wire = new TestWorker()
      installIdmlWorker(wire.workerScope, { wasmBytes: () => wasm })
      return wire
    }
  })
  const document = source.documents.find(d => d.relativePath === 'Book.idml')!
  const id = (await client.open(await document.openInput())).value
  const editorial = (await client.buildEditorial(id, {})).value
  const mapped = (await client.applyMapping(editorial, mapping)).value
  return { client, mapped, host: document.resourceHost, source, async close() { await client.dispose(); source.dispose() } }
}
const observer = (): PandocAstPort => ({
  convertMathMl: vi.fn(async () => ({ status: 'converted' as const, tex: '\\frac{x}{2}', converter: 'pandoc' as const, runtimeVersion: '3.9' as const })),
  exportAst: vi.fn(async () => ({ bytes: new Uint8Array([65]), runtimeVersion: '3.9' as const, mimeType: 'text/markdown', stderr: '' })),
  dispose: async () => { },
})
test('preparation_is_not_writer_input', async () => {
  const b = await book(), port = observer()
  try {
    let final = false, writerCallsBeforeFinalAst = 0
    const native = b.client.toPandoc
    b.client.toPandoc = async (...args) => { const result = await native(...args); final = true; return result }
    const writer = port.exportAst
    port.exportAst = async (...args) => { if (!final) writerCallsBeforeFinalAst++; return writer(...args) }
    await sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget })
    expect(writerCallsBeforeFinalAst).toBe(0)
    expect(writer).toHaveBeenCalledOnce()
    expect(port.convertMathMl).toHaveBeenCalledOnce()
    expect(b.source.ownedBytes).toBe(0)
  } finally { await b.close() }
})
test('only the Markdown writer snapshot unwraps a superscripted note call', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const b = await book(), port = observer()
  const note = { t: 'Note', c: [{ t: 'Para', c: [{ t: 'Str', c: 'Measured.' }] }] }
  const raised = { t: 'Superscript', c: [note] }
  const common: sdk.PandocDocument = {
    'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{ t: 'Para', c: [raised] }],
  }
  const original = structuredClone(common)
  try {
    const finish = b.client.toPandoc
    b.client.toPandoc = async (...args) => {
      const native = await finish(...args)
      return { ...native, value: { ...native.value, ast: common, resources: [] } }
    }
    await sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget })
    expect(common).toEqual(original)
    expect(vi.mocked(port.exportAst).mock.calls[0][0].blocks).toEqual([{ t: 'Para', c: [note] }])
    for (const format of ['docx', 'odt', 'epub'] as const) {
      const copy = structuredClone(common)
      prepareWriterDocument(copy, new Map(), format)
      expect(copy).toEqual(original)
    }
  } finally { await b.close() }
})

test('only the Markdown writer snapshot joins directly adjacent emphasis', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const { snapshotPandocAst } = await import('../src/pandoc/validate.js')
  const { chargeSnapshot } = await import('../src/pandoc/budget.js')
  const b = await book(), port = observer()
  const str = (c: string) => ({ t: 'Str', c })
  const emph = (...c: unknown[]) => ({ t: 'Emph', c })
  const first = str('ed.'), last = str('.')
  const strong = { t: 'Strong', c: [str('marked')] }
  const link = { t: 'Link', c: [['anchor', [], []], [str('site')], ['https://example.org', '']] }
  const cite = (suffix: unknown[]) => ({ t: 'Cite', c: [[{ citationId: 'gauge', citationMode: { t: 'NormalCitation' },
    citationPrefix: [], citationSuffix: suffix, citationHash: 0, citationNoteNum: 0 }], [str('Gauge')]] })
  const inlines = [emph(first), emph(last), strong, emph(first), link, emph(last), cite([emph(first), emph(last)]), emph(first)]
  const common: sdk.PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{ t: 'Para', c: inlines }] }
  const original = structuredClone(common)
  try {
    const finish = b.client.toPandoc
    b.client.toPandoc = async (...args) => {
      const native = await finish(...args)
      return { ...native, value: { ...native.value, ast: common, resources: [] } }
    }
    const meter = sdk.createRuntimeBudget(8_000_000), lease = meter.reserve({})
    try { snapshotPandocAst(common, budget, chargeSnapshot(lease)) } finally { lease.release() }
    const accounting = sdk.createRuntimeBudget(meter.peakBytes)
    await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget, accounting }))
      .rejects.toThrow(/shared runtime capacity exceeded at Markdown adjacent emphasis/i)
    expect(port.exportAst).not.toHaveBeenCalled()
    expect(accounting.ownedBytes).toBe(0)
    expect(common).toEqual(original)
    await sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget })
    expect(vi.mocked(port.exportAst).mock.calls[0][0].blocks).toEqual([
      { t: 'Para', c: [emph(first, last), strong, emph(first), link, emph(last), cite([emph(first, last)]), emph(first)] },
    ])
    expect(common).toEqual(original)
    for (const format of ['docx', 'odt', 'epub'] as const) {
      const copy = structuredClone(common)
      prepareWriterDocument(copy, new Map(), format)
      expect(copy).toEqual(original)
    }
  } finally { await b.close() }
})

test('Markdown admits adjacent emphasis storage before joining the range', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const contents = Array.from({ length: 256 }, () => ({ t: 'Str', c: 'x' }))
  const pair = () => [{ t: 'Emph', c: [{ t: 'Str', c: 'a' }] }, { t: 'Emph', c: contents }]
  const doc = (inlines: unknown[]): sdk.PandocDocument => ({
    'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{ t: 'Para', c: inlines }],
  })
  const ignored = doc([{ t: 'Cite', c: [[{ citationId: 'gauge', citationMode: { t: 'AuthorInText' },
    citationPrefix: pair(), citationSuffix: [], citationNoteNum: 0, citationHash: 0 }], pair()] }])
  const emitted = doc(pair())
  const beforeIgnored = structuredClone(ignored), beforeEmitted = structuredClone(emitted)
  const ledger = sdk.createRuntimeBudget(512), lease = ledger.reserve({})
  try {
    const full = { t: 'Emph', c: contents }
    const trailingEmpty = doc([full, { t: 'Emph', c: [] }])
    prepareWriterDocument(trailingEmpty, new Map(), 'markdown', lease)
    expect(trailingEmpty).toEqual(doc([full]))
    prepareWriterDocument(ignored, new Map(), 'markdown', lease)
    expect(ignored).toEqual(beforeIgnored)
    expect(() => prepareWriterDocument(emitted, new Map(), 'markdown', lease)).toThrow(/shared runtime capacity/i)
    expect(emitted).toEqual(beforeEmitted)
  } finally { lease.release() }
  expect(ledger.ownedBytes).toBe(0)
})

test('Markdown checks the expanded note indentation before export and keeps the common AST intact', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const b = await book(), port = observer()
  const str = (c: string) => ({ t: 'Str', c })
  const para = (...c: unknown[]) => ({ t: 'Para', c })
  const inlineCode = { t: 'Code', c: [['', [], []], '\t[code]'] }
  const codeBlock = { t: 'CodeBlock', c: [['', [], []], '\t[code]\n  tail'] }
  const prose = para(str('\tSurvey&copy;'), { t: 'Space' }, inlineCode, str('\tinside&amp;'))
  const outside = para(str('\tOutside&copy;'))
  const unindented = para(str('Inside&copy;'))
  const common: sdk.PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [
    outside, para({ t: 'Note', c: [prose, codeBlock, unindented] }),
  ] }
  const original = structuredClone(common)
  try {
    const native = b.client.toPandoc
    b.client.toPandoc = async (...args) => {
      const result = await native(...args)
      return { ...result, value: { ...result.value, ast: common, resources: [] } }
    }
    const target = { format: 'markdown' as const }
    const tight = { ...budget, maxInputBytes: JSON.stringify(common).length }
    await expect(sdk.projectDocument(b.client, b.mapped, target, port, b.host, { budget: tight }))
      .rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded', phase: 'pandoc.validate' } })
    expect(port.exportAst).not.toHaveBeenCalled()
    await sdk.projectDocument(b.client, b.mapped, target, port, b.host, { budget })
    expect(vi.mocked(port.exportAst).mock.calls[0][0].blocks).toEqual([
      outside, para({ t: 'Note', c: [
        para(str('&#9;Survey&#38;copy;'), { t: 'Space' }, inlineCode, str('\tinside&#38;amp;')), codeBlock, unindented,
      ] }),
    ])
    expect(common).toEqual(original)
    for (const format of ['docx', 'odt', 'epub'] as const) {
      const copy = structuredClone(common)
      prepareWriterDocument(copy, new Map(), format)
      expect(copy).toEqual(original)
    }
  } finally { await b.close() }
})

test('Markdown reserves leading note whitespace before replacing a writer inline', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  for (const inline of [{ t: 'Str', c: '\tSurvey' }, { t: 'Space' }]) {
    const doc: sdk.PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [
      { t: 'Para', c: [{ t: 'Note', c: [{ t: 'Para', c: [inline] }] }] },
    ] }
    const original = structuredClone(doc), ledger = sdk.createRuntimeBudget(1), lease = ledger.reserve({})
    try {
      expect(() => prepareWriterDocument(doc, new Map(), 'markdown', lease)).toThrow(/shared runtime capacity/i)
      expect(doc).toEqual(original)
    } finally { lease.release() }
    expect(ledger.ownedBytes).toBe(0)
  }
})

test('Markdown reserves the spelling of literal note references before changing source strings', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const literal = { t: 'Str', c: '&copy;'.repeat(256) }
  const doc: sdk.PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [
    { t: 'Para', c: [{ t: 'Note', c: [{ t: 'Para', c: [{ t: 'Space' }, literal] }] }] },
  ] }
  // A short indent fits, but the literal characters alone exceed this lease.
  const ledger = sdk.createRuntimeBudget(512), lease = ledger.reserve({})
  try {
    expect(() => prepareWriterDocument(doc, new Map(), 'markdown', lease)).toThrow(/shared runtime capacity/i)
    expect(literal.c).toBe('&copy;'.repeat(256))
  } finally { lease.release() }
  expect(ledger.ownedBytes).toBe(0)
})

test('Markdown refuses superscript splitting before adopting an incomplete writer array', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const text = { t: 'Str', c: 'x' }, call = { t: 'Note', c: [{ t: 'Para', c: [text] }] }
  const doc: sdk.PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {},
    blocks: [{ t: 'Para', c: [{ t: 'Superscript', c: [text, call, text] }] }] }
  const original = structuredClone(doc), accounting = sdk.createRuntimeBudget(1)
  const lease = accounting.reserve({})
  try {
    expect(() => prepareWriterDocument(doc, new Map(), 'markdown', lease))
      .toThrow(/shared runtime capacity/i)
    expect(doc).toEqual(original)
  } finally { lease.release() }
  expect(accounting.ownedBytes).toBe(0)
})

test('a split superscript reserves the attributed span contents before replacing them', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const text = { t: 'Str', c: 'Height' }
  const span = { t: 'Span', c: [['station', ['reading'], []], [text]] }
  const doc: sdk.PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {},
    blocks: [{ t: 'Para', c: [{ t: 'Superscript', c: [{ t: 'Note', c: [{ t: 'Para', c: [text] }] }, span] }] }] }
  const original = structuredClone(doc), refusal = sdk.createRuntimeBudget(1).reserve({})
  try {
    expect(() => prepareWriterDocument(doc, new Map(), 'markdown', {
      grow(reason, bytes) { if (reason === 'Markdown raised span contents') refusal.grow(reason, bytes) },
      release() {},
    })).toThrow(/shared runtime capacity/i)
    expect(doc).toEqual(original)
  } finally { refusal.release() }
})

test('unrepresentable citation notes fail before Markdown export and stay intact for other writers', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const b = await book(), port = observer()
  const text = { t: 'Str', c: 'Station' }, note = { t: 'Note', c: [{ t: 'Para', c: [text] }] }
  const sup = (...c: unknown[]) => ({ t: 'Superscript', c })
  const cite = (prefix: unknown[], suffix: unknown[], display: unknown[]) => ({ t: 'Cite', c: [[{
    citationId: 'station', citationPrefix: prefix, citationSuffix: suffix,
    citationMode: { t: 'NormalCitation' }, citationNoteNum: 0, citationHash: 0,
  }], display] })
  try {
    const finish = b.client.toPandoc
    for (const inline of [sup(cite([], [], [text, note])), cite([], [], [text, sup(note)]),
      sup(cite([note], [], [text])), sup(cite([], [note], [text])), sup(note, cite([], [], [text]))]) {
      const common: sdk.PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{ t: 'Para', c: [inline] }] }
      const original = structuredClone(common)
      b.client.toPandoc = async (...args) => {
        const native = await finish(...args)
        return { ...native, value: { ...native.value, ast: common, resources: [] } }
      }
      await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget }))
        .rejects.toMatchObject({ diagnostic: { code: 'unsupported_rule', phase: 'pandoc.export' } })
      expect(port.exportAst).not.toHaveBeenCalled()
      expect(common).toEqual(original)
      for (const format of ['docx', 'odt', 'epub'] as const) {
        const copy = structuredClone(common)
        prepareWriterDocument(copy, new Map(), format)
        expect(copy).toEqual(original)
      }
    }
  } finally { await b.close() }
})

test('discarded citation fields still check notes and qualified resources', async () => {
  const { prepareWriterDocument } = await import('../src/projection-files.js')
  const record = { citationId: 'station', citationPrefix: [], citationSuffix: [],
    citationMode: { t: 'NormalCitation' }, citationNoteNum: 0, citationHash: 0 }
  const image = { t: 'Image', c: [['', [], []], [], ['source.png', '']] }
  const raised = { t: 'Emph', c: [{ t: 'Superscript', c: [{ t: 'Cite', c: [[record], []] }] }] }
  const doc = (display: unknown[]): sdk.PandocDocument => ({ 'pandoc-api-version': [1, 23, 1, 1], meta: {},
    blocks: [{ t: 'Para', c: [{ t: 'Cite', c: [[record], display] }] }] })
  const paths = new Map([['source.png', 'r-station.png']])
  const ignored = structuredClone(raised)
  prepareWriterDocument(doc([raised, image]), paths, 'markdown')
  expect(raised).toEqual(ignored)
  expect(image.c[2]).toEqual(['r-station.png', ''])
  expect(() => prepareWriterDocument(doc([raised, image]), new Map(), 'markdown')).toThrow(/qualified native resource/)
  const nested = { t: 'Cite', c: [[record], [{ t: 'Note', c: [{ t: 'Para', c: [{ t: 'Str', c: 'Measured.' }] }] }]] }
  expect(() => prepareWriterDocument(doc([raised, nested]), new Map(), 'markdown')).toThrow(/discards notes/)
})

test('the writer owns Markdown note runs until export and releases them before publication', async () => {
  const b = await book(), port = observer(), ledger = sdk.createRuntimeBudget(8_000_000)
  let ownsRuns = false
  const accounting: sdk.RuntimeAccounting = {
    get availableBytes() { return ledger.availableBytes },
    offer: ledger.offer,
    reserve(charges) {
      const lease = ledger.reserve(charges)
      let writerRuns = false
      return {
        grow(owner, bytes) {
          lease.grow(owner, bytes)
          if (owner === 'Markdown superscript run') writerRuns = ownsRuns = true
          if (owner === 'published artifact copy') expect(ownsRuns).toBe(false)
        },
        release() { if (writerRuns) ownsRuns = false; lease.release() },
      }
    },
  }
  const text = { t: 'Str', c: 'x' }
  try {
    const finish = b.client.toPandoc, write = port.exportAst
    b.client.toPandoc = async (...args) => {
      const native = await finish(...args)
      const ast = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{ t: 'Para', c: [
        { t: 'Superscript', c: [text, { t: 'Note', c: [{ t: 'Para', c: [text] }] }] },
      ] }] }
      return { ...native, value: { ...native.value, ast, resources: [] } }
    }
    port.exportAst = (...args) => { expect(ownsRuns).toBe(true); return write(...args) }
    await sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget, accounting })
  } finally { await b.close() }
  expect(ledger.ownedBytes).toBe(0)
})
test('stale_math_supplement_rejected', async () => {
  const b = await book(), port = observer()
  try {
    const native = b.client.toPandoc
    b.client.toPandoc = (id, supplements, options) => native(id, supplements.map(s => ({ ...s, generation: s.generation + 1 })), options)
    await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget })).rejects.toMatchObject({ code: expect.stringMatching(/math|stale/) })
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally { await b.close() }
})
test('rejects changed resource bytes, stale supplies, endnote loss and output overruns', async () => {
  const b = await book(), port = observer()
  try {
    for (const reason of ['digest', 'correlation'] as const) {
      const host: sdk.ResourceHost = {
        async read(req, signal) {
          const reply = await b.host.read(req, signal)
          if (reply.status !== 'ok') throw Error('expected test image')
          if (reason === 'digest') reply.bytes[0] ^= 1
          else reply.generation++
          return reply
        }
      }
      await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, host, { budget })).rejects.toBeDefined()
      expect(b.source.ownedBytes).toBe(0)
    }
    expect(port.exportAst).not.toHaveBeenCalled()
    const large = { ...port, exportAst: async () => ({ bytes: new Uint8Array(800), mimeType: 'text/markdown', stderr: '', runtimeVersion: '3.9' as const }) }
    await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, large, b.host, { budget: { ...budget, maxOutputBytes: 700 } })).rejects.toBeDefined()
    expect(b.source.ownedBytes).toBe(0)
  } finally { await b.close() }
  const end = await book(true)
  try {
    await expect(sdk.projectDocument(end.client, end.mapped, { format: 'docx' }, port, end.host, { budget })).rejects.toThrow(/endnote/i)
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally { await end.close() }
})
test('flat_names_keep_two_images', async () => {
  const b = await book(), port = observer()
  try {
    const writer = port.exportAst
    port.exportAst = async (ast, format, options) => {
      expect(Object.keys(options.files ?? {})).toHaveLength(2)
      for (const bytes of Object.values(options.files ?? {})) bytes.fill(0)
      return writer(ast, format, options)
    }
    const artifact = await sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget })
    const expected = bookFiles().slice(2)
    expect(Object.keys(artifact.files)).toHaveLength(2)
    for (const row of artifact.receipt.media.filter(m => m.disposition === 'linked')) {
      const image = expected.find(f => f.name === row.originalPath)!
      expect([...artifact.files[row.filename!]]).toEqual(image.bytes)
      expect(row.byteLength).toBe(image.bytes.length)
    }
    expect(b.source.ownedBytes).toBe(0)
    const badTarget = { format: 'markdown' as const, metadata: { title: { kind: 'MetaString' as const, value: 'not emitted' } } }
    await expect(sdk.projectDocument(b.client, b.mapped, badTarget, port, b.host, { budget })).rejects.toThrow(/metadata/i)
    const tight = { ...budget, maxOutputBytes: 200 }
    await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget: tight })).rejects.toThrow(/budget/i)
  } finally { await b.close() }
})
test('unsupported_media_keeps_caption', async () => {
  const b = await book(), port = observer()
  try {
    const out = await sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget })
    expect(out.receipt.media[0]).toMatchObject({ originalPath: 'Links/plate.tif', placeholder: 'nonEmbeddable', filename: null, byteLength: 0 })
    const [ast] = vi.mocked(port.exportAst).mock.calls[0]
    for (const text of ['Archival', 'caption', 'Links/plate.tif', 'Links/east/photo.png']) expect(JSON.stringify(ast.blocks)).toContain(text)
    expect(Object.values(out.files)).toHaveLength(2)
  } finally { await b.close() }
})

test('captures an inherited Markdown media directory accessor before native preparation', async () => {
  const b = await book(), port = observer()
  let reads = 0
  let directory: 'media' | undefined = 'media'
  const options = Object.assign(Object.create({ get markdownMediaDirectory() { reads++; return directory } }), { budget })
  try {
    const pending = sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, options)
    directory = undefined
    const out = await pending
    expect(reads).toBe(1)
    const basenames = Object.keys(vi.mocked(port.exportAst).mock.calls[0][2].files!)
    expect(basenames).toHaveLength(2)
    expect(basenames.every(name => /^r-[0-9a-f]+\.png$/.test(name))).toBe(true)
    expect(Object.keys(out.files)).toEqual(basenames.map(name => 'media/' + name))
  } finally { await b.close() }
})

test('rejects invalid Markdown media directory values before native work, including for Office', async () => {
  const preparePandoc = vi.fn(async () => { throw Error('unexpected native preparation') })
  const client = { preparePandoc } as unknown as sdk.IdmlClient
  for (const value of [null, '', 'Media', 'media/', '../media', [], {}, 0, true]) {
    for (const format of ['markdown', 'docx', 'odt'] as const) {
      const options = { budget, markdownMediaDirectory: value }
      await expect(sdk.projectDocument(client, {} as never, { format }, observer(), { read: vi.fn() },
        options as unknown as sdk.ProjectionOptions)).rejects.toMatchObject({ diagnostic: { code: 'invalid_contract' } })
    }
  }
  expect(preparePandoc).not.toHaveBeenCalled()
})

test('linked media paths fit the exact Markdown output budget and reuse the existing file slots', async () => {
  const b = await book()
  const project = (options: sdk.ProjectionOptions) =>
    sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, observer(), b.host, options)
  function outputBytes({ bytes, files, receipt, diagnostics }: sdk.ProjectedArtifact) {
    const copy = structuredClone(receipt)
    const fileBytes = Object.values(files).reduce((total, bytes) => total + bytes.length, bytes.length)
    let exact = fileBytes
    let measured: number
    do {
      copy.options.budget.maxOutputBytes = exact
      measured = fileBytes + new TextEncoder().encode(JSON.stringify({ receipt: copy, diagnostics })).length
      if (measured === exact) return exact
      exact = measured
    } while (true)
  }
  const accounting = sdk.createRuntimeBudget(8_000_000)
  const twoFiles = { ...budget, maxFiles: 2 }
  try {
    const baseline = await project({ budget: twoFiles, accounting })
    const defaultPeak = accounting.peakBytes
    const atDefaultPeak = sdk.createRuntimeBudget(defaultPeak)
    const again = await project({ budget: twoFiles, accounting: atDefaultPeak, markdownMediaDirectory: undefined })
    expect(again.files).toEqual(baseline.files)
    expect(again.receipt.media).toEqual(baseline.receipt.media)
    expect(atDefaultPeak.peakBytes).toBe(defaultPeak)
    expect(atDefaultPeak.ownedBytes).toBe(0)
    const options = { budget: twoFiles, accounting, markdownMediaDirectory: 'media' as const }
    const optedIn = await project(options)
    expect(Object.keys(optedIn.files)).toHaveLength(2)
    expect(accounting.peakBytes).toBeGreaterThan(defaultPeak)
    const maxOutputBytes = outputBytes(optedIn)
    expect(maxOutputBytes).toBeGreaterThan(outputBytes(baseline))
    await expect(project({ ...options, budget: { ...twoFiles, maxOutputBytes } })).resolves.toMatchObject({ files: optedIn.files })
    for (const tight of [{ ...twoFiles, maxOutputBytes: maxOutputBytes - 1 }, { ...twoFiles, maxFiles: 1 }]) {
      await expect(project({ ...options, budget: tight })).rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded' } })
      expect(accounting.ownedBytes).toBe(0)
      expect(b.source.ownedBytes).toBe(0)
    }
  } finally { await b.close() }
})

test('cancelled Markdown media reads and writes release ownership before retry', async () => {
  const b = await book()
  const accounting = sdk.createRuntimeBudget(8_000_000)
  const options = { budget, accounting, markdownMediaDirectory: 'media' as const }
  const project = (port: PandocAstPort, host: sdk.ResourceHost, signal?: AbortSignal) =>
    sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, host, { ...options, signal })
  try {
    for (const cancel of ['read', 'write']) {
      const stop = new AbortController(), port = observer()
      const host: sdk.ResourceHost = { async read(...args) {
        const supply = await b.host.read(...args)
        if (cancel === 'read') stop.abort()
        return supply
      } }
      const exportAst = port.exportAst
      port.exportAst = async (...args) => {
        const result = await exportAst(...args)
        stop.abort()
        return result
      }
      await expect(project(port, host, stop.signal)).rejects.toMatchObject({ name: 'AbortError' })
      expect(exportAst).toHaveBeenCalledTimes(cancel === 'read' ? 0 : 1)
      expect(accounting.ownedBytes).toBe(0)
      expect(b.source.ownedBytes).toBe(0)
      const retry = await project(observer(), b.host)
      expect(Object.keys(retry.files)).toHaveLength(2)
      expect(Object.keys(retry.files).every(name => name.startsWith('media/r-'))).toBe(true)
      expect(accounting.ownedBytes).toBe(0)
    }
  } finally { await b.close() }
})
test('checks cancellation after the writer and keeps the caller’s mapping reusable', async () => {
  const b = await book(), port = observer(), stop = new AbortController()
  try {
    const writer = port.exportAst
    port.exportAst = async (...args) => { const result = await writer(...args); stop.abort(); return result }
    await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget, signal: stop.signal })).rejects.toMatchObject({ name: 'AbortError' })
    expect(b.source.ownedBytes).toBe(0)
    expect((await b.client.mappedDocument(b.mapped)).value.paragraphs.length).toBeGreaterThan(1)
  } finally { await b.close() }
})
test('package evidence rejects undefined Office styles and conflicting functional character styles', async () => {
  const { verifyPackage, prepareWriterDocument } = await import('../src/projection-files.js')
  const { zip } = await import('./fixtures/assembly.js')
  const bytes = zip([['styles.xml', new TextEncoder().encode('<office:styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"/>')]])
  await expect(verifyPackage(bytes, 'odt', [], new Map([['IDML-P-title', 'paragraph']]), budget, new AbortController().signal)).rejects.toThrow(/style/i)
  const ast: sdk.PandocDocument = {
    'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{
      t: 'Para', c: [
        { t: 'Span', c: [['', ['term'], []], [{ t: 'Code', c: [['', [], []], 'content'] }]] },
      ]
    }]
  }
  expect(() => prepareWriterDocument(ast, new Map(), 'docx')).toThrow(/style/i)
})
test('provider ceilings and the writer policy survive injection and caller changes', async () => {
  const b = await book(), port = observer()
  try {
    const invalidBudget = { ...port, budget: { ...budget, maxInputBytes: NaN } }
    await expect(sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, invalidBudget, b.host, { budget })).rejects.toThrow(/budget/i)
    const artifact = await sdk.projectDocument(b.client, b.mapped, { format: 'markdown' }, port, b.host, { budget })
    artifact.receipt.options.writer.noteKinds.push('endnote')
    const end = await book(true)
    try {
      await expect(sdk.projectDocument(end.client, end.mapped, { format: 'markdown' }, port, end.host, { budget })).rejects.toThrow(/endnote/i)
    } finally { await end.close() }
  } finally { await b.close() }
})
test('validates and budgets an explicit Office reference before an injected writer can use it', async () => {
  const b = await book(), port = observer()
  try {
    const bad = { filename: 'reference.docx', bytes: new Uint8Array([1, 2, 3]) }
    await expect(sdk.projectDocument(b.client, b.mapped, { format: 'docx' }, port, b.host, { budget, referenceDoc: bad })).rejects.toBeDefined()
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally { await b.close() }
})
test('orphaned package bytes do not qualify an image insertion', async () => {
  const { verifyPackage, sha256 } = await import('../src/projection-files.js')
  const { zip, png } = await import('./fixtures/assembly.js')
  const doc = new TextEncoder().encode('<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>')
  const bytes = zip([['word/document.xml',doc],['word/media/orphan.png',png]])
  const b = await book()
  try {
    const artifact = await sdk.projectDocument(b.client,b.mapped,{format:'markdown'},observer(),b.host,{budget})
    const media = [{...artifact.receipt.media[1],sha256:await sha256(png)}]
    await expect(verifyPackage(bytes,'docx',media,new Map(),budget,new AbortController().signal)).rejects.toThrow(/image/i)
  } finally { await b.close() }
})

test('embedded aliases share one verified file without merging native placements', async () => {
  const { projectionFiles, sha256 } = await import('../src/projection-files.js')
  const bytes = Uint8Array.of(1, 2, 3), hash = await sha256(bytes)
  const image = (id: number): import('../src/generated/contracts.js').Output.ProjectionResource => ({
    origin: { kind: 'embedded', id }, bytes: [...bytes], sha256: hash, path: 'embedded/' + hash + '.png',
    mediaType: 'image/png', source: {part:'Stories/Book.xml',nativeId:'logo'+id,locator:{column:1,line:1,unit:'unicodeScalar'}},
    alternative:null,captionNode:null,graphicNode:id,matchedBy:null,originalReference:'logo.png',
    placeholder:null,placement:id,shapeNode:id,
  })
  const host = {read: async () => { throw Error('An embedded image needs no host') }}
  const resolve = (rows: ReturnType<typeof image>[]) => projectionFiles(rows,host,1,'docx',bytes.length,1,new AbortController().signal)
  const first = image(30), second = image(39)
  const copies = sdk.createRuntimeBudget(3), descriptions = sdk.createRuntimeBudget(10000)
  const copy = copies.reserve({}), descriptionsLease = descriptions.reserve({})
  try {
    await projectionFiles([first,second], host, 1, 'docx', 3, 1, new AbortController().signal, copy, descriptions, descriptionsLease)
    expect(copies.ownedBytes).toBe(3)
  } finally { copy.release(); descriptionsLease.release() }
  const tight = sdk.createRuntimeBudget(2).reserve({})
  let read = 0
  const observed = new Proxy([1,2,3], { get(target, key, receiver) {
    if (key === '0') read++
    return Reflect.get(target, key, receiver)
  } })
  try {
    const meta = descriptions.reserve({})
    try {
      await expect(projectionFiles([{...first,bytes:observed}], host, 1, 'docx', 3, 1, new AbortController().signal, tight, descriptions, meta))
        .rejects.toMatchObject({diagnostic:{code:'limit_exceeded'}})
    } finally { meta.release() }
    expect(read).toBe(0)
  } finally { tight.release() }
  const {files,media} = await resolve([first, second])
  expect(Object.keys(files)).toHaveLength(1)
  expect(media.map(m => [m.placement,m.origin])).toEqual([[30,first.origin],[39,second.origin]])
  expect(media[1].filename).toBe(media[0].filename)
  expect((await resolve([second,first])).media[0].filename).toBe(media[0].filename)
  await expect(resolve([first,{...second,sha256:'f'.repeat(64)}])).rejects.toMatchObject({diagnostic:{code:'invalid_contract'}})
  await expect(resolve([first,{...second,bytes:[1,2,4]}])).rejects.toMatchObject({diagnostic:{code:'asset_integrity'}})
  await expect(resolve([first,{...second,mediaType:'image/gif'}])).rejects.toMatchObject({diagnostic:{code:'invalid_contract'}})
})
test('repeated derivative placements reuse verified bytes and check distinct buffers', async () => {
  const { projectionFiles, sha256 } = await import('../src/projection-files.js')
  const { png } = await import('./fixtures/assembly.js')
  const owned = Uint8Array.from(png), hash = await sha256(owned)
  const image = (index: number): import('../src/generated/contracts.js').Output.ProjectionResource => ({
    derivation: { index, recipe: 'tiff-to-png-v1', converter: 'imagemagick-wasm', converterVersion: '0.0.46',
      assetSha256: 'a'.repeat(64), sourceSha256: 'b'.repeat(64), sourceByteLength: 128, sourceMediaType: 'image/tiff',
      outputSha256: hash, outputByteLength: owned.length, outputMediaType: 'image/png', width: 1, height: 1 },
    sha256: hash, bytes: null, mediaType: 'image/png', path: 'images/plate.png', originalReference: 'plate.tif',
    origin: { kind: 'manifest', id: 'plate' },
    source: { part: 'Stories/Book.xml', nativeId: null, locator: { line: 1, column: 1, unit: 'unicodeScalar' } },
    alternative: null, captionNode: null, graphicNode: index, matchedBy: null, placeholder: null, placement: index, shapeNode: index,
  })
  const host = { read: async () => { throw Error('An owned derivative needs no resource read') } }
  const prepare = (second: Uint8Array<ArrayBuffer>, index: number) =>
    projectionFiles([image(0), image(index)], host, 1, 'docx', owned.length, 1, new AbortController().signal,
      undefined, undefined, undefined, new Map([[0, owned], [index, second]]))
  const scan = vi.spyOn(owned, 'some')
  try {
    const shared = await prepare(owned, 0)
    expect(scan).not.toHaveBeenCalled()
    expect(Object.values(shared.files)).toHaveLength(1)
    expect(Object.values(shared.files)[0]).toBe(owned)
    expect(shared.media.map(item => item.filename)).toEqual([shared.media[0].filename, shared.media[0].filename])
  } finally { scan.mockRestore() }
  expect(Object.values((await prepare(owned.slice(), 1)).files)).toHaveLength(1)
  const conflicting = owned.slice()
  conflicting[conflicting.length - 1] ^= 1
  await expect(prepare(conflicting, 1)).rejects.toMatchObject({ diagnostic: { code: 'asset_integrity' } })
})
test('metadata admission considers writer, property name, and complete value shape', async () => {
  const b = await book(), port = observer()
  try {
    for (const format of ['docx','odt','epub'] as const) {
      const title = {kind:'MetaMap' as const,value:{title:{kind:'MetaString' as const,value:'nested'}}}
      await expect(sdk.projectDocument(b.client,b.mapped,{format,metadata:{title}},port,b.host,{budget}))
        .rejects.toMatchObject({diagnostic:{code:'unsupported_rule',message:expect.stringMatching(/metadata/i)}})
    }
    const shelf = {kind:'MetaString' as const,value:'Archive 42'}
    await expect(sdk.projectDocument(b.client,b.mapped,{format:'epub',metadata:{'archive-shelf-mark':shelf}},port,b.host,{budget}))
      .rejects.toMatchObject({diagnostic:{code:'unsupported_rule',message:expect.stringMatching(/metadata/i)}})
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally { await b.close() }
})

test('EPUB navigation must resolve its own image and cannot stand in for chapter content', async () => {
  const { verifyPackage, sha256 } = await import('../src/projection-files.js')
  const {zip, png} = await import('./fixtures/assembly.js')
  const b = await book()
  const xhtml = (src?: string) => new TextEncoder().encode('<html xmlns="http://www.w3.org/1999/xhtml"><body>' +
    (src ? '<img src="'+src+'"/>' : '') + '</body></html>')
  try {
    const artifact = await sdk.projectDocument(b.client,b.mapped,{format:'markdown'},observer(),b.host,{budget})
    const media = [{...artifact.receipt.media[1],sha256:await sha256(png)}]
    const check = (nav: string, chapter?: string) => verifyPackage(zip([
      ['EPUB/nav.xhtml',xhtml(nav)],['EPUB/text/ch001.xhtml',xhtml(chapter)],['EPUB/media/file0.png',png]
    ]),'epub',media,new Map(),budget,new AbortController().signal)
    await expect(check('../media/file0.png','../media/file0.png')).rejects.toMatchObject({diagnostic:{code:'conversion_failed'}})
    await expect(check('media/file0.png')).rejects.toMatchObject({diagnostic:{code:'conversion_failed'}})
    await expect(check('media/file0.png','../media/file0.png')).resolves.toBeUndefined()
  } finally {await b.close()}
})

test('shared capacity bounds expanded reference and writer verification before decoding', async () => {
  const { verifyReference, verifyPackage } = await import('../src/projection-files.js')
  const { zip } = await import('./fixtures/assembly.js')
  const enc = new TextEncoder(), signal = new AbortController().signal
  const data = zip([['mimetype', enc.encode('application/vnd.oasis.opendocument.text')],
    ['meta.xml', enc.encode('<a>' + ' '.repeat(32000) + '</a>')]])
  const ledger = sdk.createRuntimeBudget(12000)
  expect(data.length).toBeLessThan(1000)
  await expect(verifyReference(data, 'odt', budget, signal, 'house.odt', ledger))
    .rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded' } })
  await expect(verifyPackage(data, 'odt', [], new Map(), budget, signal, new Map([['title','x']]), ledger))
    .rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded' } })
  expect(ledger.ownedBytes).toBe(0)
})

test('projection binds an injected result range before reading provider metadata', async () => {
  const ResizableBuffer = ArrayBuffer as unknown as new (length: number, options: { maxByteLength: number }) => ArrayBuffer & { resize(bytes: number): void }
  const buffer = new ResizableBuffer(1, { maxByteLength: 65536 })
  const backing = new Uint8Array(buffer)
  backing[0] = 65
  const port = observer()
  port.exportAst = async () => ({ bytes: backing, get runtimeVersion() { buffer.resize(65536); return '3.9' as const },
    mimeType: 'text/markdown', stderr: '' })
  const b = await book(), accounting = sdk.createRuntimeBudget(8_000_000)
  try {
    const out = await sdk.projectDocument(b.client, b.mapped, { format:'markdown' }, port, b.host, {budget, accounting})
    expect([...out.bytes]).toEqual([65])
    expect(out.receipt.artifact.byteLength).toBe(1)
    expect(accounting.ownedBytes).toBe(0)
  } finally { await b.close() }
})

// Sample only between XML parts. Subtract the same ZIP with style inspection disabled
// to isolate the retained index from the compressed archive and ZIP directory.
async function styleIndexAfterParts(format: 'docx' | 'odt', parts: [string, string][], styles: Map<string, string>) {
  const { verifyPackage } = await import('../src/projection-files.js')
  const { zip } = await import('./fixtures/assembly.js')
  const entries: [string, string][] = [...parts, ['end-of-fixture', '']]
  const data = zip(entries.map(([name, xml]) => [name, new TextEncoder().encode(xml)]))
  async function sample(expected: Map<string, string>) {
    const ledger = sdk.createRuntimeBudget(4_000_000), samples: number[] = []
    const accounting: sdk.RuntimeAccounting = {
      get availableBytes() { return ledger.availableBytes },
      offer: ledger.offer,
      reserve(charges) {
        const lease = ledger.reserve(charges)
        return {
          release: lease.release,
          grow(owner, bytes) {
            if (owner === 'writer package member') samples.push(ledger.ownedBytes)
            lease.grow(owner, bytes)
          },
        }
      },
    }
    try { await verifyPackage(data, format, [], expected, budget, new AbortController().signal, new Map(), accounting) }
    finally { expect(ledger.ownedBytes).toBe(0) }
    return samples
  }
  const baseline = await sample(new Map()), verified = await sample(styles)
  expect(verified).toHaveLength(entries.length)
  return verified.slice(1).map((bytes, i) => bytes - baseline[i + 1])
}

test('ODT retains distinct style definitions and uses once across repeated definitions', async () => {
  const definition = (name: string, family: string) => '<style:style style:name="' + name + '" style:family="' + family + '"/>'
  const wrap = (defs: string) => '<styles xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0">' + defs + '</styles>'
  const both = definition('Body', 'paragraph') + definition('Term', 'text')
  const parts: [string, string][] = [['styles.xml', wrap(both)], ['content.xml',
    '<doc xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">' +
    '<text:p text:style-name="Body"/><text:span text:style-name="Term"/>'.repeat(10) + '</doc>']]
  const expected = new Map([['Body', 'paragraph'], ['Term', 'text']])
  const [oneDefinition, oneWithUse] = await styleIndexAfterParts('odt', parts, new Map([['Body', 'paragraph']]))
  const [twoDefinitions, bothWithUses] = await styleIndexAfterParts('odt', parts, expected)
  expect(oneDefinition).toBeGreaterThan(0)
  expect(twoDefinitions).toBeGreaterThan(oneDefinition)
  expect(bothWithUses - twoDefinitions).toBeGreaterThan(oneWithUse - oneDefinition)
  expect(oneWithUse).toBeGreaterThan(oneDefinition)
  parts[0][1] = wrap(both.repeat(20) + definition('Body', 'text'))
  expect(await styleIndexAfterParts('odt', parts, expected)).toEqual([twoDefinitions, bothWithUses])
})

test.each([
  [undefined, 'tiff-to-png-v1'],
  ['tiff-to-png-v1', 'tiff-to-png-v1'],
  ['psd-to-png-v1', 'psd-to-png-v1'],
  ['tiff-and-psd-to-png-v1', 'tiff-and-psd-to-png-v1'],
] as const)('captures image conversion policy %s as %s during single-document projection', async (requested, effective) => {
  const target: import('../src/generated/contracts.js').ProjectionTarget = {
    format: 'markdown', ...(requested && { imageConversion: requested }),
  }
  const preparePandoc = vi.fn(async () => { throw new Error('observed preparation') })
  const client = { preparePandoc } as unknown as sdk.IdmlClient
  const imageConversion = { convert: vi.fn(), dispose: vi.fn() }
  await expect(sdk.projectDocument(client, {} as import('../src/generated/contracts.js').MappedId, target, observer(), { read: vi.fn() },
    { budget, imageConversion })).rejects.toThrow('observed preparation')
  expect(preparePandoc).toHaveBeenCalledWith({}, { format: 'markdown', imageConversion: effective }, expect.anything())
  expect(target).toEqual({ format: 'markdown', ...(requested && { imageConversion: requested }) })
  expect(imageConversion.dispose).not.toHaveBeenCalled()
})
