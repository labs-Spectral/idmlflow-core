import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { expect, test, vi } from 'vitest'
import * as sdk from '../src/index.js'
import type { CompositionRequest, CompositionOccurrence } from '../src/index.js'
import { imageConversionDefaults } from '../src/images/limits.js'
import { installIdmlWorker } from '../src/worker/runtime.js'
import { TestWorker, wasm } from './fixtures/blocking-engine.js'
import { bookFiles, budget, limits, mapping } from './fixtures/projection-book.js'
import { file, zip } from './fixtures/assembly.js'

const hash = (data: Uint8Array) => createHash('sha256').update(data).digest('hex')
const book = bookFiles()
const files = book.map(({ name, bytes }) => file(name, Uint8Array.from(bytes)))
const chapter = (id: string): CompositionOccurrence => ({ id, source: { files }, mapping, scope: 'chapter' })
const request = (...occurrences: CompositionOccurrence[]): CompositionRequest => ({
  occurrences,
  referencePolicy: 'keep-text',
  order: { source: 'manual', modifiedByUser: false },
  target: { format: 'markdown', markdownMediaDirectory: 'media' },
})
function setup(accounting?: sdk.RuntimeAccounting) {
  const client = sdk.createIdmlClient({
    limits,
    accounting,
    workerFactory() {
      const worker = new TestWorker()
      installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
      return worker
    },
  })
  const port: sdk.PandocAstPort = {
    exportAst: vi.fn(
      async () => ({ bytes: Uint8Array.of(65), runtimeVersion: '3.9', mimeType: 'text/markdown', stderr: '' }) as const
    ),
    convertMathMl: vi.fn(
      async () => ({ status: 'converted', converter: 'pandoc', runtimeVersion: '3.9', tex: 'x' }) as const
    ),
    async dispose() {},
  }
  return { client, port, options: { budget, assemblyLimits: limits, accounting } }
}
test('checks repeated qualified occurrences and binds one ordered write and its verified sidecars', async () => {
  const ledger = sdk.createRuntimeBudget(300_000_000)
  const { client, port, options } = setup(ledger)
  const input = request(chapter('one'), chapter('two'))
  try {
    const ready = await sdk.checkComposition(client, input, port, options)
    expect(ready).toMatchObject({ exportable: true, binding: expect.any(String) })
    expect(port.exportAst).not.toHaveBeenCalled()
    expect(ledger.ownedBytes).toBe(0)
    const reversed = request(chapter('two'), chapter('one'))
    await expect(
      sdk.composeDocument(client, reversed, port, { ...options, expectedBinding: ready.binding! })
    ).rejects.toMatchObject({ diagnostic: { code: 'composition-binding-mismatch' } })
    expect(port.exportAst).not.toHaveBeenCalled()
    const artifact = await sdk.composeDocument(client, input, port, { ...options, expectedBinding: ready.binding! })
    expect(port.exportAst).toHaveBeenCalledTimes(1)
    expect(artifact.receipt.occurrences.map((c) => [c.id, c.position, c.source.sha256])).toEqual([
      ['one', 0, hash(Uint8Array.from(book[0].bytes))],
      ['two', 1, hash(Uint8Array.from(book[0].bytes))],
    ])
    expect(artifact.receipt.occurrences[0].media).toHaveLength(artifact.receipt.occurrences[1].media.length)
    expect(Object.keys(artifact.files)).toHaveLength(2)
    for (const [name, data] of Object.entries(artifact.files)) {
      expect(name).toMatch(/^media\//)
      expect(artifact.receipt.files[name]).toEqual({ sha256: hash(data), byteLength: data.length })
    }
    expect(ledger.ownedBytes).toBe(0)
  } finally {
    await client.dispose()
  }
})
test('binds the effective image conversion policy and preserves the implicit TIFF policy', async () => {
  const { client, port, options } = setup()
  const images = { convert: vi.fn(), dispose: vi.fn(), limits: imageConversionDefaults }
  const withImages = { ...options, imageConversion: images }
  const alternateLimits = { ...imageConversionDefaults, maxPsdLayers: imageConversionDefaults.maxPsdLayers - 1 }
  const alternate = { ...options, imageConversion: { ...images, limits: alternateLimits } }
  const base = request(chapter('one'))
  const tiff = { ...base, target: { ...base.target, imageConversion: 'tiff-to-png-v1' as const } }
  const mixed = { ...base, target: { ...base.target, imageConversion: 'tiff-and-psd-to-png-v1' as const } }
  try {
    const legacy = await sdk.checkComposition(client, base, port, withImages)
    const tiffCheck = await sdk.checkComposition(client, tiff, port, withImages)
    const mixedCheck = await sdk.checkComposition(client, mixed, port, withImages)
    expect(legacy).toMatchObject({ exportable: true, binding: expect.any(String) })
    expect(tiffCheck.binding).toBe(legacy.binding)
    expect(mixedCheck).toMatchObject({ exportable: true, binding: expect.any(String) })
    expect(mixedCheck.binding).not.toBe(tiffCheck.binding)
    expect((await sdk.checkComposition(client, tiff, port, alternate)).binding).toBe(tiffCheck.binding)
    expect((await sdk.checkComposition(client, mixed, port, alternate)).binding).not.toBe(mixedCheck.binding)
    await expect(sdk.composeDocument(client, mixed, port, { ...withImages, expectedBinding: tiffCheck.binding! }))
      .rejects.toMatchObject({ diagnostic: { code: 'composition-binding-mismatch' } })
    expect(port.exportAst).not.toHaveBeenCalled()
    const artifact = await sdk.composeDocument(client, mixed, port, { ...withImages, expectedBinding: mixedCheck.binding! })
    expect(artifact.receipt.preparation.imageRecipe).toBe('tiff-and-psd-to-png-v1')
    expect(artifact.receipt.preparation.imageLimits).toMatchObject({ maxPsdLayers: imageConversionDefaults.maxPsdLayers })
    expect(images.convert).not.toHaveBeenCalled()
    expect(images.dispose).not.toHaveBeenCalled()
  } finally {
    await client.dispose()
  }
})

test('requires an exact document selector and captures the caller request before asynchronous preparation', async () => {
  const { client, port, options } = setup()
  const pair = [
    file('a/Book.idml', Uint8Array.from(book[0].bytes)),
    file('b/Book.idml', Uint8Array.from(book[0].bytes)),
  ]
  try {
    for (const document of [undefined, { relativePath: 'Book.idml' }, { resourceId: 'unknown' }]) {
      const blocked = await sdk.checkComposition(
        client,
        request({ ...chapter('x'), source: { files: pair, document } }),
        port,
        options
      )
      expect(blocked).toMatchObject({
        exportable: false,
        binding: null,
        issues: [expect.objectContaining({ occurrenceId: 'x' })],
      })
    }
    const input = request({ ...chapter('x'), source: { files: pair, document: { relativePath: 'b/Book.idml' } } })
    const pending = sdk.composeDocument(client, input, port, options)
    pair.reverse()
    Object.assign(input.target, { format: 'odt' })
    Object.assign(input.occurrences[0], { id: 'changed' })
    const result = await pending
    expect(result.receipt.occurrences[0]).toMatchObject({ id: 'x', source: { relativePath: 'b/Book.idml' } })
    expect(result.format).toBe('markdown')
  } finally {
    await client.dispose()
  }
})
test('keeps native pagination warnings and turns them into localized strict corrections before writing', async () => {
  const { client, port, options } = setup()
  const bytes = execFileSync('python3', ['tests/fixtures/synthetic/pandoc/projection.py', 'pandoc-policy-pagination'])
  const input = request({ id: 'ch', source: { files: [file('one.idml', bytes)] }, mapping: {} })
  try {
    const lenient = await sdk.checkComposition(client, input, port, options)
    expect(lenient.exportable).toBe(true)
    expect(lenient.issues.filter((i) => i.diagnostic.code === 'link-page-number-text')).toMatchObject([
      { kind: 'warning', occurrenceId: 'ch', diagnostic: { part: 'Stories/Main.xml' } },
    ])
    const strict = await sdk.checkComposition(client, { ...input, referencePolicy: 'strict' }, port, options)
    expect(strict).toMatchObject({ exportable: false, binding: null })
    expect(strict.issues.filter((i) => i.kind === 'correction')).toMatchObject([
      { occurrenceId: 'ch', diagnostic: { code: 'link-page-number-text' } },
    ])
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally {
    await client.dispose()
  }
})
test('refuses cumulative source bytes, overlong occurrence tables and cancellation before or during the writer', async () => {
  const ledger = sdk.createRuntimeBudget(300_000_000)
  const { client, port, options } = setup(ledger)
  const input = request(chapter('one'), chapter('two'))
  try {
    for (const compositionLimits of [{ maxOccurrences: 1 }, { maxSourceBytes: book[0].bytes.length * 2 - 1 }]) {
      const result = await sdk.checkComposition(client, input, port, { ...options, compositionLimits })
      expect(result).toMatchObject({
        exportable: false,
        binding: null,
        issues: expect.arrayContaining([
          expect.objectContaining({ diagnostic: expect.objectContaining({ code: 'limit_exceeded' }) }),
        ]),
      })
      expect(ledger.ownedBytes).toBe(0)
    }
    const signal = AbortSignal.abort(Error('cancel before'))
    await expect(sdk.composeDocument(client, input, port, { ...options, signal })).rejects.toThrow('cancel before')
    expect(port.exportAst).not.toHaveBeenCalled()
    const controller = new AbortController()
    vi.mocked(port.exportAst).mockImplementationOnce(async () => {
      controller.abort(Error('cancel writer'))
      return { bytes: Uint8Array.of(65), mimeType: 'text/markdown', runtimeVersion: '3.9', stderr: '' }
    })
    await expect(sdk.composeDocument(client, input, port, { ...options, signal: controller.signal })).rejects.toThrow(
      'cancel writer'
    )
    expect(ledger.ownedBytes).toBe(0)
  } finally {
    await client.dispose()
  }
})
test('browser facade shares its operation lock, aborts disposal, and admits its own composition limits', async () => {
  const runtime = sdk.createBrowserRuntime({
    limits,
    budget,
    wasmAssetUrl: new URL('http://localhost/unused'),
    loadPandocWasm: async () => {
      throw Error('unexpected writer')
    },
    hostPolicy: { idmlHeapBytes: 40_000_000, pandocHeapBytes: 160_000_000, maxSharedBytes: 500_000_000 },
    compositionLimits: { maxOccurrences: 1 },
  })
  const baseline = runtime.ownedBytes
  try {
    expect(await runtime.checkComposition(request(chapter('x'), chapter('y')))).toMatchObject({
      exportable: false,
      binding: null,
    })
    const source = await sdk.collectAssembly(files, { limits })
    try {
      let notify!: () => void, release!: () => void
      const started = new Promise<void>((resolve) => {
          notify = resolve
        }),
        gate = new Promise<void>((resolve) => {
          release = resolve
        })
      const doc = source.documents[0]
      const slow = {
        ...doc,
        async openInput(signal?: AbortSignal) {
          notify()
          await gate
          return doc.openInput(signal)
        },
      }
      const work = runtime.checkComposition(request({ ...chapter('slow'), source: slow }))
      await started
      await expect(runtime.compose(request(chapter('other')))).rejects.toThrow(/active/)
      await expect(runtime.convert(files, mapping, { format: 'markdown' })).rejects.toThrow(/active/)
      expect(runtime.ownedBytes).toBeGreaterThan(baseline)
      const disposed = runtime.dispose()
      release()
      await expect(work).rejects.toMatchObject({ name: 'AbortError' })
      await disposed
      expect(runtime.ownedBytes).toBe(0)
    } finally {
      source.dispose()
    }
  } finally {
    await runtime.dispose()
  }
})
test('binds equal-size changed IDML, valid images, invalid image bytes, and host scope', async () => {
  const { client, port, options } = setup()
  const variant = (label: string) => execFileSync('python3', ['tests/fixtures/writers/book.py', label])
  const { pngWithComment } = await import('./fixtures/assembly.js')
  const make = (variantName: string, image: string, invalid: string): CompositionOccurrence => ({
    ...chapter('fixed'),
    source: {
      files: [
        file('Book.idml', variant(variantName)),
        file('Links/invalid.png', Buffer.from(invalid)),
        file('Links/east/photo.png', pngWithComment(image)),
        file('Links/west/photo.png', pngWithComment('other')),
      ],
    },
  })
  try {
    const a = make('chapter-east', 'east', 'xxxx')
    const binding = (await sdk.checkComposition(client, request(a), port, options)).binding!
    expect(binding).toMatch(/^[a-f0-9]{64}$/)
    for (const alternate of [
      make('chapter-west', 'east', 'xxxx'),
      make('chapter-east', 'west', 'xxxx'),
      make('chapter-east', 'east', 'yyyy'),
      { ...a, scope: 'shared' as const },
    ]) {
      await expect(
        sdk.composeDocument(client, request(alternate), port, { ...options, expectedBinding: binding })
      ).rejects.toMatchObject({
        diagnostic: { code: 'composition-binding-mismatch' },
      })
    }
    expect(port.exportAst).not.toHaveBeenCalled()
    const pair = request(a, { ...make('chapter-west', 'west', 'yyyy'), id: 'west' })
    const result = await sdk.composeDocument(client, pair, port, options)
    const ast = vi.mocked(port.exportAst).mock.calls[0][0]
    const headings = ast.blocks.filter(
      (b): b is { t: 'Header'; c: unknown[] } => !!b && typeof b === 'object' && 't' in b && b.t === 'Header'
    )
    expect(
      headings.map((h) => (h.c[2] as { t: string; c?: string }[]).map((n) => (n.t === 'Space' ? ' ' : n.c)).join(''))
    ).toEqual(['Eastern Atlas', 'Return Passage', 'Western Atlas', 'Return Passage'])
    expect(result.receipt.occurrences[0].source.byteLength).toBe(result.receipt.occurrences[1].source.byteLength)
    expect(result.receipt.occurrences[0].reads).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ relativePath: 'Links/invalid.png', sha256: hash(Buffer.from('xxxx')) }),
      ])
    )
    expect(Object.keys(result.files)).toHaveLength(3)
    expect(result.receipt.occurrences[0].media[1].filename).not.toBe(result.receipt.occurrences[1].media[1].filename)
    expect(result.receipt.occurrences[0].media[2].filename).toBe(result.receipt.occurrences[1].media[2].filename)
  } finally {
    await client.dispose()
  }
})
test('snapshots opened source bytes immediately and releases inputs and observed supplies when a reread changes', async () => {
  const { client, port, options } = setup()
  const source = await sdk.collectAssembly(files, { limits })
  const doc = source.documents[0]
  try {
    const mutable = {
      ...doc,
      async openInput(signal?: AbortSignal) {
        const opened = await doc.openInput(signal)
        return {
          ...opened,
          get bytes() {
            const view = opened.bytes
            queueMicrotask(() => view.fill(0))
            return view
          },
        }
      },
    }
    const ready = await sdk.checkComposition(client, request({ ...chapter('ch'), source: mutable }), port, options)
    expect(ready).toMatchObject({ exportable: true })
    let releases = 0,
      success = 0
    const seen = new Set<string>()
    const host: sdk.ResourceHost = {
      async read(req, signal) {
        const reply = await doc.resourceHost.read(req, signal)
        if (reply.status !== 'ok') return reply
        success++
        if (seen.has(req.resourceId)) reply.bytes[0] ^= 1
        seen.add(req.resourceId)
        return {
          ...reply,
          release() {
            releases++
            reply.release()
          },
        }
      },
    }
    const unstable = {
      ...doc,
      resourceHost: host,
      async openInput(signal?: AbortSignal) {
        return { ...(await doc.openInput(signal)), resourceHost: host }
      },
    }
    const blocked = await sdk.checkComposition(client, request({ ...chapter('ch'), source: unstable }), port, options)
    expect(blocked).toMatchObject({ exportable: false, binding: null })
    expect(blocked.issues.at(-1)).toMatchObject({ occurrenceId: 'ch', diagnostic: { code: 'asset_integrity' } })
    expect(success).toBeGreaterThan(0)
    expect(releases).toBe(success)
    expect(port.exportAst).not.toHaveBeenCalled()
    expect(source.ownedBytes).toBe(0)
  } finally {
    source.dispose()
    await client.dispose()
  }
})
test('checks actual prepared cost, common Office metadata and reference identity before one writer call', async () => {
  const { client, port, options } = setup()
  const enc = new TextEncoder()
  const bytes = zip([
    ['mimetype', enc.encode('application/vnd.oasis.opendocument.text')],
    [
      'styles.xml',
      enc.encode(
        '<o:document-styles xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:s="urn:oasis:names:tc:opendocument:xmlns:style:1.0"><o:styles><s:style s:name="IDML-P-epigraph" s:family="paragraph"/><s:style s:name="IDML-C-term" s:family="text"/></o:styles></o:document-styles>'
      ),
    ],
  ])
  const input = {
    ...request(chapter('one')),
    metadata: { title: 'The Atlas', lang: 'fr' },
    target: { format: 'odt' as const, referenceDoc: { filename: 'Atlas.odt', bytes } },
  }
  try {
    const checked = await sdk.checkComposition(client, input, port, options)
    expect(checked).toMatchObject({
      exportable: true,
      cost: { occurrencesPrepared: 1, sourceBytes: book[0].bytes.length },
    })
    expect(checked.cost.resourceReadBytes).toBeGreaterThan(0)
    expect(checked.cost.elapsedMs).toBeGreaterThan(0)
    const renamed = { ...input, target: { ...input.target, referenceDoc: { filename: 'Other.odt', bytes } } }
    await expect(
      sdk.composeDocument(client, renamed, port, { ...options, expectedBinding: checked.binding! })
    ).rejects.toMatchObject({ diagnostic: { code: 'composition-binding-mismatch' } })
    expect(port.exportAst).not.toHaveBeenCalled()
    const markdown = { ...input, target: { format: 'markdown' as const } }
    expect(await sdk.checkComposition(client, markdown, port, options)).toMatchObject({
      exportable: false,
      binding: null,
    })
  } finally {
    await client.dispose()
  }
})
test('enforces per-occurrence media capacity even when the combined writer admits both images', async () => {
  const { client, port, options } = setup()
  try {
    const result = await sdk.checkComposition(client, request(chapter('one')), port, {
      ...options,
      occurrenceBudget: { ...budget, maxFiles: 1 },
    })
    expect(result).toMatchObject({ exportable: false, binding: null })
    expect(result.issues.at(-1)).toMatchObject({ occurrenceId: 'one', diagnostic: { code: 'limit_exceeded' } })
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally {
    await client.dispose()
  }
})
test('waits for the final cooperative host read on cancellation without a shared ledger', async () => {
  const { client, port, options } = setup()
  const source = await sdk.collectAssembly(files, { limits }),
    doc = source.documents[0]
  let started!: () => void, unblock!: () => void
  const began = new Promise<void>((resolve) => {
      started = resolve
    }),
    gate = new Promise<void>((resolve) => {
      unblock = resolve
    })
  let outstanding = 0,
    settled = false
  const host: sdk.ResourceHost = {
    async read(req, signal) {
      outstanding++
      started()
      try {
        await gate
        return await doc.resourceHost.read(req, signal)
      } finally {
        outstanding--
      }
    },
  }
  const blocked = {
    ...doc,
    resourceHost: host,
    async openInput(signal?: AbortSignal) {
      return { ...(await doc.openInput(signal)), resourceHost: host }
    },
  }
  const controller = new AbortController()
  try {
    const work = sdk.checkComposition(client, request({ ...chapter('x'), source: blocked }), port, {
      ...options,
      signal: controller.signal,
    })
    const done = work.finally(() => {
      settled = true
    })
    void done.catch(() => {})
    await began
    controller.abort(Error('obsolete check'))
    await new Promise((resolve) => setTimeout(resolve, 5))
    expect(settled).toBe(false)
    unblock()
    await expect(done).rejects.toThrow('obsolete check')
    expect(outstanding).toBe(0)
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally {
    unblock()
    source.dispose()
    await client.dispose()
  }
})
test('retains labels and disambiguates both destinations when native keep-text removes a colliding link', async () => {
  const { client, port, options } = setup()
  const bytes = execFileSync('python3', ['tests/fixtures/synthetic/pandoc/projection.py', 'pandoc-policy-links'])
  const ch: CompositionOccurrence = {
    id: 'a',
    source: { files: [file('Policy.idml', bytes)] },
    mapping: {
      rules: [
        { source: { category: 'paragraph', name: 'Drop' }, target: { kind: 'Delete' } },
        { source: { category: 'character', name: 'Strong' }, target: { kind: 'Strong' } },
      ],
    },
  }
  try {
    const result = await sdk.composeDocument(client, request(ch, { ...ch, id: 'b' }), port, options)
    const ast = vi.mocked(port.exportAst).mock.calls[0][0]
    const wire = JSON.stringify(ast.blocks)
    expect(wire).toContain('duplicate')
    expect(wire).not.toMatch(/Hidden%2eINDD|Other\.indd#|file:\/\/\//)
    expect(wire).toMatch(/#ch1_a\d+/)
    expect(wire).toMatch(/#ch2_a\d+/)
    expect(result.receipt.counts.byCode['link-removed-excluded-target']).toBeGreaterThanOrEqual(2)
    expect(result.receipt.counts.corrections).toBe(0)
  } finally {
    await client.dispose()
  }
})
test('uses native client limits when a structural open input uses its defaults, and binds runtime capacity', async () => {
  const { client, port } = setup()
  const source = await sdk.collectAssembly(files, { limits }),
    doc = source.documents[0]
  const supplied = {
    ...doc,
    async openInput(signal?: AbortSignal) {
      const { limits: _limits, ...input } = await doc.openInput(signal)
      return input
    },
  }
  try {
    const input = request({ ...chapter('x'), source: supplied })
    const ledger = sdk.createRuntimeBudget(20_000_000)
    const check = await sdk.checkComposition(client, input, port, { budget, accounting: ledger })
    expect(check.exportable).toBe(true)
    expect(ledger.ownedBytes).toBe(0)
    const changed = sdk.createRuntimeBudget(21_000_000)
    await expect(
      sdk.composeDocument(client, input, port, { budget, accounting: changed, expectedBinding: check.binding! })
    ).rejects.toMatchObject({ diagnostic: { code: 'composition-binding-mismatch' } })
    expect(changed.ownedBytes).toBe(0)
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally {
    source.dispose()
    await client.dispose()
  }
})

test('refuses oversized selections and unknown writer operands before opening a native document', async () => {
  const { client, port, options } = setup()
  const open = vi.spyOn(client, 'open')
  try {
    const input = request(chapter('one'), chapter('two'))
    const total = files.reduce((n, f) => n + f.file.size, 0)
    const tooLarge = await sdk.checkComposition(client, input, port, {
      ...options,
      compositionLimits: { maxSelectionBytes: 2 * total - 1 },
    })
    expect(tooLarge).toMatchObject({ exportable: false, binding: null })
    const changed = { ...input, target: { ...input.target, definitions: [{ term: 0 }] } }
    expect(await sdk.checkComposition(client, changed, port, options)).toMatchObject({
      exportable: false,
      binding: null,
    })
    expect(open).not.toHaveBeenCalled()
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally {
    await client.dispose()
  }
})

test('releases every owned byte on a constrained shared budget, and transfers the publication after cleanup', async () => {
  const { client, port, options } = setup()
  const source = await sdk.collectAssembly(files, { limits })
  try {
    const doc = source.documents[0]
    let reads = 0
    const host = {
      get read() {
        if (++reads > 1) throw Error('Host method read more than once')
        return doc.resourceHost.read.bind(doc.resourceHost)
      },
    }
    const supplied = {
      ...doc,
      resourceHost: host,
      async openInput(signal?: AbortSignal) {
        return { ...(await doc.openInput(signal)), resourceHost: host }
      },
    }
    const short = sdk.createRuntimeBudget(1024)
    const refused = await sdk.checkComposition(client, request(chapter('one')), port, { ...options, accounting: short })
    expect(refused).toMatchObject({
      exportable: false,
      issues: expect.arrayContaining([
        expect.objectContaining({ diagnostic: expect.objectContaining({ code: 'limit_exceeded' }) }),
      ]),
    })
    expect(short.ownedBytes).toBe(0)
    expect(port.exportAst).not.toHaveBeenCalled()
    const ledger = sdk.createRuntimeBudget(30_000_000)
    let publication: sdk.RuntimeLease | undefined
    const result = await sdk.composeDocument(client, request({ ...chapter('single'), source: supplied }), port, {
      ...options,
      accounting: ledger,
      retainArtifact(lease) {
        expect(source.ownedBytes).toBe(0)
        publication = lease
      },
    })
    expect(reads).toBe(1)
    expect(publication).toBeDefined()
    expect(ledger.ownedBytes).toBeGreaterThan(result.bytes.length)
    expect(Object.keys(result.receipt.assets)).toHaveLength(2)
    for (const placement of result.receipt.occurrences[0].media) {
      if (placement.assetKey) expect(result.receipt.assets[placement.assetKey].locations).toContain(placement.filename)
    }
    publication!.release()
    expect(ledger.ownedBytes).toBe(0)
  } finally {
    source.dispose()
    await client.dispose()
  }
})

test('selects the exact ZIP namespace or stable document ID when two archives contain the same member', async () => {
  const { client, port, options } = setup()
  const name = 'Folder/Chapter.idml'
  const packages = ['a', 'b'].map((label) => file(label + '.zip', zip([[name, Uint8Array.from(book[0].bytes)]])))
  const assembly = await sdk.collectAssembly(packages, { limits })
  try {
    const wanted = assembly.documents.find((d) => d.archivePath === 'b.zip')!
    for (const document of [{ relativePath: name, archivePath: 'b.zip' }, { resourceId: wanted.resourceId }]) {
      const input = request({ ...chapter('selected'), source: { files: packages, document } })
      const result = await sdk.composeDocument(client, input, port, options)
      expect(result.receipt.occurrences[0].source).toMatchObject({
        selection: 'collected-files',
        archivePath: 'b.zip',
        relativePath: name,
        resourceId: wanted.resourceId,
      })
    }
    const invalid = await sdk.checkComposition(
      client,
      request({ ...chapter('x'), source: { files: packages, document: { relativePath: name } } }),
      port,
      options
    )
    expect(invalid).toMatchObject({ exportable: false, binding: null })
  } finally {
    assembly.dispose()
    await client.dispose()
  }
})

test('checks the complete minimum publication envelope before writing', async () => {
  const { client, port, options } = setup()
  const bytes = execFileSync('python3', ['tests/fixtures/synthetic/pandoc/projection.py', 'pandoc-policy-pagination'])
  const input = request({ id: 'chapter', source: { files: [file('One.idml', bytes)] }, mapping: {} })
  try {
    for (const maxOutputBytes of [2_800, 3_200, 3_600]) {
      const tight = { ...options, budget: { ...budget, maxOutputBytes } }
      const check = await sdk.checkComposition(client, input, port, tight)
      expect(check).toMatchObject({ exportable: false, binding: null })
      expect(check.issues.at(-1)).toMatchObject({
        kind: 'blocker',
        occurrenceId: null,
        diagnostic: { code: 'limit_exceeded' },
      })
      await expect(sdk.composeDocument(client, input, port, tight)).rejects.toMatchObject({
        diagnostic: { code: 'limit_exceeded' },
      })
      expect(port.exportAst).not.toHaveBeenCalled()
    }
    const size = async (maxOutputBytes: number) => {
      const allowed = { ...options, budget: { ...budget, maxOutputBytes } }
      const check = await sdk.checkComposition(client, input, port, allowed)
      expect(check.exportable).toBe(true)
      const { receipt, bytes, diagnostics } = await sdk.composeDocument(client, input, port, {
        ...allowed,
        expectedBinding: check.binding!,
      })
      return bytes.length + new TextEncoder().encode(JSON.stringify({ receipt, diagnostics })).length
    }
    const exact = await size(4_000)
    expect(await size(exact)).toBe(exact)
    const short = await sdk.checkComposition(client, input, port, {
      ...options,
      budget: { ...budget, maxOutputBytes: exact - 1 },
    })
    expect(short.exportable).toBe(false)
    expect(port.exportAst).toHaveBeenCalledTimes(2)
  } finally {
    await client.dispose()
  }
})

test('attributes an unsupported native note to its occurrence with the same story path in both sources', async () => {
  const { client, port, options } = setup()
  const second = execFileSync('python3', ['tests/fixtures/writers/book.py', 'endnote'])
  const input = request(chapter('ordinary'), { ...chapter('endnotes'), source: { files: [file('Book.idml', second)] } })
  try {
    const result = await sdk.checkComposition(client, input, port, options)
    expect(result).toMatchObject({ exportable: false, binding: null })
    expect(result.issues.filter((i) => i.kind === 'blocker')).toMatchObject([
      { occurrenceId: 'endnotes', diagnostic: { part: 'Stories/Book.xml', code: 'unsupported_rule' } },
    ])
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally {
    await client.dispose()
  }
})

test('preflights the sidecars and their fingerprints in the same UTF-8 publication envelope', async () => {
  const { client, port, options } = setup()
  const input = request({ ...chapter('illustrations'), provenance: { credit: '木'.repeat(4_000) } })
  try {
    const generous = { ...options, budget: { ...budget, maxOutputBytes: 99_999 } }
    const { receipt, diagnostics, bytes, files } = await sdk.composeDocument(client, input, port, generous)
    const sidecars = Object.values(files)
    expect(sidecars).toHaveLength(2)
    const exact =
      new TextEncoder().encode(JSON.stringify({ receipt, diagnostics })).length +
      bytes.length +
      sidecars.reduce((sum, v) => sum + v.length, 0)
    expect(String(exact)).toHaveLength(5)
    for (const [maxOutputBytes, exportable] of [
      [exact, true],
      [exact - 1, false],
    ] as const) {
      const result = await sdk.checkComposition(client, input, port, {
        ...options,
        budget: { ...budget, maxOutputBytes },
      })
      expect(result.exportable).toBe(exportable)
    }
    expect(port.exportAst).toHaveBeenCalledTimes(1)
  } finally {
    await client.dispose()
  }
})

test('attributes unavailable native capabilities locally and common metadata failures to the writer', async () => {
  const { client, port, options } = setup()
  const native = client.toPandoc
  let projections = 0
  client.toPandoc = async (...args) => {
    const result = await native(...args)
    if (++projections === 2)
      result.value.capabilities.push({
        ast: 'native',
        model: 'native',
        construction: 'test-feature',
        occurrences: 1,
        outputs: { markdown: { representation: 'notProjected', requirement: 'unsupported', writerQualified: false } },
      })
    return result
  }
  try {
    const input = request(chapter('first'), chapter('second'))
    const local = await sdk.checkComposition(client, input, port, options)
    expect(local.issues.filter((i) => i.kind === 'blocker')).toMatchObject([
      { occurrenceId: 'second', diagnostic: { code: 'unsupported_rule' } },
    ])
    const shared = await sdk.checkComposition(
      client,
      { ...input, metadata: { title: 'A common title' } },
      port,
      options
    )
    expect(shared.issues.filter((i) => i.kind === 'blocker')).toMatchObject([
      { occurrenceId: null, diagnostic: { code: 'unsupported_rule' } },
    ])
    expect(port.exportAst).not.toHaveBeenCalled()
  } finally {
    await client.dispose()
  }
})

test('keeps just one owned buffer for a verified derivative and rejects conflicting reported identities', async () => {
  const { RetainedDerivatives } = await import('../src/projection-images.js')
  const { png } = await import('./fixtures/assembly.js')
  const cache = new RetainedDerivatives(png.length, 1)
  const source = new Uint8Array(png),
    digest = hash(source)
  const original = await cache.capture(source, digest)
  source[0] ^= 1
  expect(original).toEqual(png)
  expect(await cache.capture(new Uint8Array(png), digest)).toBe(original)
  await expect(cache.capture(source, digest)).rejects.toMatchObject({ diagnostic: { code: 'asset_integrity' } })
  await expect(cache.capture(source, hash(source))).rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded' } })
})
