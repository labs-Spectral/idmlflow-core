import { expect, test, vi } from 'vitest'
import { prepareExport } from '../../src/pandoc/request.js'
import { createPandocAstPort, type PandocAstOptions, type PandocDocument } from '../../src/pandoc/port.js'
const budget = { maxInputBytes: 1_000_000, maxOutputBytes: 1_000_000, maxDepth: 80, maxNodes: 5000, maxFiles: 4 }
const ast: PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [{ t: 'Plain', c: [{ t: 'Str', c: 'été' }] }] }
function setup(host = budget) {
  const load = vi.fn(async () => { throw new Error('unexpected asset acquisition') })
  return { port: createPandocAstPort({ budget: host, loadPandocWasm: load }), load }
}
test('rejects_wrong_api_before_worker', async () => {
  const { port, load } = setup()
  await expect(port.exportAst({ ...ast, 'pandoc-api-version': [1, 23, 1, 2] } as unknown as PandocDocument, 'markdown', { budget })).rejects.toThrow(/version/i)
  expect(load).not.toHaveBeenCalled()
  await port.dispose()
})
test('counts_utf8_and_files', async () => {
  const size = Buffer.byteLength(JSON.stringify(ast)) + 10
  const { port, load } = setup({ ...budget, maxInputBytes: size - 1 })
  const options = { budget, files: { 'a.png': new Uint8Array(6) }, referenceDoc: { filename: 'base.docx', bytes: new Uint8Array(4) } }
  await expect(port.exportAst(ast, 'docx', options)).rejects.toThrow(/budget|limit/i)
  await expect(port.exportAst(ast, 'docx', { ...options, budget: { ...budget, maxFiles: 1 } })).rejects.toThrow(/budget|limit/i)
  expect(load).not.toHaveBeenCalled()
  await port.dispose()
})
test('rejects reserved files, collisions, unprovided binary media and writer flags before loading', async () => {
  const { port, load } = setup()
  for (const name of ['../photo.png', 'stdout', 'input/output', 'asset:foo', 'file:///x']) {
    await expect(port.exportAst(ast, 'markdown', { budget, files: { [name]: new Uint8Array(1) } })).rejects.toThrow(/file|path|name/i)
  }
  await expect(port.exportAst(ast, 'docx', { budget, files: { r: new Uint8Array(1) }, referenceDoc: { filename: 'r', bytes: new Uint8Array(1) } })).rejects.toThrow()
  await expect(port.exportAst(ast, 'markdown', { budget, filter: 'x' } as PandocAstOptions)).rejects.toThrow()
  const image = { t: 'Image', c: [['', [], []], [], ['https://example.invalid/a.png', '']] }
  await expect(port.exportAst({ ...ast, blocks: [{ t: 'Para', c: [image] }] }, 'docx', { budget })).rejects.toThrow(/file|resource|image/i)
  expect(load).not.toHaveBeenCalled()
  await port.dispose()
})

test('refuses undeclared EPUB cover, stylesheet and raw media reads', async () => {
  const { port, load } = setup()
  const raw = { t: 'RawBlock', c: ['html', '<video src="remote.mp4" poster="../cover.png"></video>'] }
  for (const key of ['cover-image', 'stylesheet', 'css']) {
    await expect(port.exportAst({ ...ast, meta: { [key]: { t: 'MetaString', c: 'missing.file' } } }, 'epub', { budget })).rejects.toThrow(/file|resource/i)
  }
  await expect(port.exportAst({ ...ast, blocks: [raw] }, 'epub', { budget })).rejects.toThrow(/file|resource/i)
  expect(load).not.toHaveBeenCalled()
  await port.dispose()
})

test('releases a cancelled request even when its loader ignores the signal', async () => {
  let release: ((bytes: Uint8Array) => void) | undefined
  const load = vi.fn(() => new Promise<Uint8Array>(resolve => { release = resolve }))
  const port = createPandocAstPort({ budget, loadPandocWasm: load })
  const controller = new AbortController()
  const first = port.exportAst(ast, 'markdown', { budget, signal: controller.signal })
  const second = port.exportAst(ast, 'markdown', { budget })
  const late = release!
  controller.abort()
  await expect(first).rejects.toMatchObject({ name: 'AbortError' })
  expect(load).toHaveBeenCalledTimes(2)
  late(new Uint8Array())
  await port.dispose()
  await expect(second).rejects.toMatchObject({ name: 'AbortError' })
})

test('sends exactly the reference and file bytes checked against the budget', () => {
  const ResizableBuffer = ArrayBuffer as unknown as new (size: number, options: { maxByteLength: number }) => ArrayBuffer & { resize(size: number): void }
  const buffer = new ResizableBuffer(1, { maxByteLength: 10 })
  const files = {
    a: new Uint8Array(buffer),
    get b() { buffer.resize(10); return new Uint8Array(1) },
  }
  let reads = 0
  const referenceDoc = { get filename() { return ++reads === 1 ? 'base.docx' : 'stdin' }, bytes: new Uint8Array(1) }
  const limit = { ...budget, maxInputBytes: Buffer.byteLength(JSON.stringify(ast)) + 3 }
  const job = prepareExport(ast, 'docx', { budget: limit, files, referenceDoc }, limit)
  expect(job.reference).toBe('base.docx')
  expect(job.files.get('a')).toHaveLength(1)
})

test('rejects out-of-range wasm32 list starts before acquiring the runtime', async () => {
  const { port, load } = setup()
  for (const n of [-2147483649, 2147483648]) {
    const blocks = [{ t: 'OrderedList', c: [[n, { t: 'Decimal' }, { t: 'Period' }], []] }]
    await expect(port.exportAst({ ...ast, blocks }, 'markdown', { budget })).rejects.toMatchObject({
      diagnostic: { code: 'invalid_contract', phase: 'pandoc.validate', severity: 'error' },
    })
  }
  expect(load).not.toHaveBeenCalled()
  await port.dispose()
})

test('serializes the one bounded snapshot used for version and grammar validation', () => {
  const alternate = { ...ast, 'pandoc-api-version': [1, 23, 1, 2], blocks: [{ t: 'False', c: [{ t: 'Str', c: 'été' }] }] }
  expect(Buffer.byteLength(JSON.stringify(alternate))).toBe(Buffer.byteLength(JSON.stringify(ast)))
  let serializingHost = false
  const changesOnReread = new Proxy(ast, { get(target, key, receiver) {
    if (key === 'toJSON') serializingHost = true
    return Reflect.get(serializingHost ? alternate : target, key, receiver)
  } })
  const exact = { ...budget, maxInputBytes: Buffer.byteLength(JSON.stringify(ast)) }
  const result = prepareExport(changesOnReread, 'markdown', { budget: exact }, exact)
  expect(JSON.parse(new TextDecoder().decode(result.input))).toEqual(ast)
  expect(serializingHost).toBe(false)
})

test('checks only selected EPUB metadata paths and treats cover as a scalar', () => {
  const file = { t: 'MetaString', c: 'used.css' }
  const unavailable = { t: 'MetaString', c: 'unused.css' }
  const files = { 'used.css': new Uint8Array(2) }
  expect(() => prepareExport({ ...ast, meta: { css: { t: 'MetaList', c: [file] }, stylesheet: unavailable } },
    'epub', { budget, files }, budget)).not.toThrow()
  expect(() => prepareExport({ ...ast, meta: { stylesheet: unavailable } }, 'epub', { budget, files }, budget))
    .toThrow(expect.objectContaining({ diagnostic: expect.objectContaining({ code: 'resource_missing', part: 'unused.css' }) }))
  expect(() => prepareExport({ ...ast, meta: { 'cover-image': { t: 'MetaList', c: [file] } } },
    'epub', { budget, files }, budget)).toThrow()
})

test('reports typed diagnostics for local failures with known source context', async () => {
  const { port, load } = setup()
  await expect(port.exportAst({ ...ast, 'pandoc-api-version': [1, 23, 1, 2] } as unknown as PandocDocument, 'markdown', { budget }))
    .rejects.toMatchObject({ diagnostic: { code: 'incompatible_version', phase: 'pandoc.validate', severity: 'error', locator: null } })
  await expect(port.exportAst(ast, 'markdown', { budget: { ...budget, maxNodes: 1 } }))
    .rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded', phase: 'pandoc.validate', severity: 'error' } })
  const math = { sourceId: 'Story/F1', mode: 'inline' as const, mathmlSha256: 'bad', mathml: '<math/>' }
  await expect(port.convertMathMl(math)).rejects.toMatchObject({
    diagnostic: { code: 'invalid_contract', phase: 'pandoc.math', severity: 'error', part: 'Story/F1' },
  })
  expect(load).not.toHaveBeenCalled()
  await port.dispose()
})

test('equal-byte host changes cannot add deeper nodes after validation', () => {
  const nested = { ...ast, blocks: [{ t: 'Plain', c: [{ t: 'Emph', c: [{ t: 'Strong', c: [{ t: 'Str', c: 'x' }] }] }] }] }
  const original = { ...ast, blocks: [{ t: 'Plain', c: [{ t: 'Str', c: '' }] }] }
  const size = Buffer.byteLength(JSON.stringify(nested))
  original.blocks[0].c[0].c = 'x'.repeat(size - Buffer.byteLength(JSON.stringify(original)))
  const limits = { ...budget, maxDepth: 6, maxNodes: 14, maxInputBytes: size }
  expect(() => prepareExport(nested, 'markdown', { budget: limits }, limits)).toThrow(/budget/)
  let reread = false
  const host = new Proxy(original, { get(target, key) {
    if (key === 'toJSON') reread = true
    return Reflect.get(reread ? nested : target, key)
  } })
  const output = prepareExport(host, 'markdown', { budget: limits }, limits)
  expect(output.input.byteLength).toBe(size)
  expect(JSON.parse(new TextDecoder().decode(output.input))).toEqual(original)
})

test('classifies malformed reference and unsupported formats at the typed boundary', async () => {
  const { port, load } = setup()
  await expect(port.exportAst(ast, 'docx', { budget, referenceDoc: null } as unknown as PandocAstOptions))
    .rejects.toMatchObject({ diagnostic: { code: 'invalid_contract', phase: 'pandoc.resources' } })
  await expect(port.exportAst(ast, 'other' as 'markdown', { budget }))
    .rejects.toMatchObject({ diagnostic: { code: 'unsupported_rule', phase: 'pandoc.export' } })
  expect(load).not.toHaveBeenCalled()
  await port.dispose()
})

test('shared abort releases the owned loader and all queued callers', async () => {
  const controller = new AbortController()
  controller.signal.addEventListener('abort', event => event.stopImmediatePropagation())
  let owned: AbortSignal | undefined
  const port = createPandocAstPort({budget, loadPandocWasm: signal => {
    owned = signal
    return new Promise(() => {})
  }})
  const outcome = () => port.exportAst(ast, 'markdown', { budget, signal: controller.signal }).catch(e => e.name)
  const active = outcome(), queued = outcome()
  try {
    controller.abort()
    expect(owned?.aborted).toBe(true)
    expect(await Promise.all([active, queued])).toEqual(['AbortError', 'AbortError'])
  } finally { await port.dispose() }
})

test('rejects a well-formed digest for different equation bytes before loading Pandoc', async () => {
  const {port, load} = setup()
  try {
    await expect(port.convertMathMl({sourceId:'Story/Eq', mode:'inline', mathml:'<math><mi>α</mi></math>', mathmlSha256:'0'.repeat(64)}))
      .rejects.toMatchObject({diagnostic:{code:'asset_integrity',part:'Story/Eq',phase:'pandoc.math'}})
    expect(load).not.toHaveBeenCalled()
  } finally { await port.dispose() }
})

test('output streams reserve replacement backing before retiring the old file', async () => {
  const { OutputFile } = await import('../../src/pandoc/output-file.js')
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const ledger = createRuntimeBudget(15)
  const out = new OutputFile(30, 'pandoc.export', ledger)
  const err = new OutputFile(30, 'pandoc.export', ledger)
  const first = out.path_open(0, 0n, 0).fd_obj!
  const second = err.path_open(0, 0n, 0).fd_obj!
  first.fd_write(new Uint8Array(6))
  second.fd_write(new Uint8Array(2))
  expect(() => first.fd_allocate(0n, 8n)).toThrow(/capacity/)
  expect(out.data.length).toBe(6)
  first.fd_filestat_set_size(4n)
  first.fd_pwrite(new Uint8Array(2), 6n)
  expect(ledger.ownedBytes).toBe(10)
  expect(ledger.peakBytes).toBe(14)
})

test('provider snapshots refuse shared graph or file costs before loading Pandoc', async () => {
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  for (const [limit, files] of [[500, {}], [9000, { pic: new Uint8Array(10000) }]] as const) {
    const ledger = createRuntimeBudget(limit)
    const { port, load } = setup()
    try {
      await expect(port.exportAst(ast, 'markdown', { budget, files }, { accounting: ledger, retain: () => {} }))
        .rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded' } })
      expect(load).not.toHaveBeenCalled()
      expect(ledger.ownedBytes).toBe(0)
    } finally { await port.dispose() }
  }
})

test('other WASI file descriptors obey the same growth capacity as declared streams', async () => {
  const { File, OpenFile, WASI } = await import('@bjorn3/browser_wasi_shim')
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const { meterWasiIo } = await import('../../src/pandoc/output-file.js')
  const ledger = createRuntimeBudget(10), extra = new File(new Uint8Array())
  const wasi = new WASI([], [], [new OpenFile(extra)], {debug:false})
  const additional = new Map()
  meterWasiIo(wasi, () => ledger, () => ({ limit: 100, phase: 'pandoc.export', additional }))
  wasi.wasiImport.fd_allocate(0, 0n, 6n)
  expect(() => wasi.wasiImport.fd_filestat_set_size(0, 8n)).toThrow(/capacity/)
  expect(extra.data.length).toBe(6)
})

test('an accounted asset load drains before cancellation returns its job input', async () => {
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const ledger = createRuntimeBudget(100000), stop = new AbortController()
  let enter!: () => void, settle!: (value: Uint8Array) => void
  const entered = new Promise<void>(resolve => { enter = resolve })
  const port = createPandocAstPort({ budget, loadPandocWasm: () => { enter(); return new Promise(resolve => { settle = resolve }) } })
  const outcome = port.exportAst(ast, 'markdown', { budget, signal: stop.signal }, { accounting: ledger, retain: () => {} })
  try {
    await entered
    stop.abort()
    expect(ledger.ownedBytes).toBeGreaterThan(0)
    settle(new Uint8Array())
    await expect(outcome).rejects.toMatchObject({ name: 'AbortError' })
    expect(ledger.ownedBytes).toBe(0)
  } finally { await port.dispose() }
})

test('read and write descriptors account one transferred iovec at a time', async () => {
  const { File, OpenFile, WASI } = await import('@bjorn3/browser_wasi_shim')
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const { meterWasiIo } = await import('../../src/pandoc/output-file.js')
  const ledger = createRuntimeBudget(130), file = new File(new Uint8Array([1, 2]))
  const wasi = new WASI([], [], [new OpenFile(file)], { debug: false })
  const memory = new WebAssembly.Memory({initial:1}), view = new DataView(memory.buffer)
  wasi.inst = { exports: { memory } }
  meterWasiIo(wasi, () => ledger, () => undefined)
  for (const i of [0, 1]) { view.setUint32(i * 8, 128, true); view.setUint32(i * 8 + 4, 500, true) }
  expect(wasi.wasiImport.fd_read(0, 0, 2, 64)).toBe(0)
  expect(view.getUint32(64, true)).toBe(2)
  expect(ledger.peakBytes).toBe(130)
  expect(() => wasi.wasiImport.fd_write(0, 0, 2, 64)).toThrow(/capacity/)
  expect(file.data.length).toBe(2)
})

test('the writer offer remains exclusive through a delayed termination and rejects stale job reports', async () => {
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const manifest = (await import('../../src/pandoc/asset-manifest.json')).default
  const ledger = createRuntimeBudget(100000)
  let dispatch!: (id: number) => void, join!: () => void
  const sent = new Promise<number>(resolve => { dispatch = resolve })
  const joined = new Promise<void>(resolve => { join = resolve })
  class WorkerDouble {
    static active: WorkerDouble
    onmessage?: (event: {data: unknown}) => void
    constructor() { WorkerDouble.active = this }
    postMessage(message: {id: number}, buffers: ArrayBuffer[]) { structuredClone(message, {transfer:buffers}); dispatch(message.id) }
    terminate() { return joined }
  }
  vi.stubGlobal('Worker', WorkerDouble)
  const stop = new AbortController(), retain = vi.fn()
  const port = createPandocAstPort({ budget, loadPandocWasm: async () => new Uint8Array(manifest.wasm.bytes) })
  try {
    const job = port.exportAst(ast, 'markdown', {budget, signal:stop.signal}, {accounting:ledger, retain})
    const id = await sent
    expect(ledger.availableBytes).toBe(0)
    expect(ledger.peakBytes).toBeLessThan(100000)
    WorkerDouble.active.onmessage?.({ data:{id:id+1,ok:true,allocationUse:{peak:6,live:6}} })
    stop.abort()
    expect(ledger.availableBytes).toBe(0)
    expect(retain).not.toHaveBeenCalled()
    join()
    await expect(job).rejects.toMatchObject({name:'AbortError'})
    expect(ledger.availableBytes).toBe(100000)
  } finally { join(); await port.dispose(); vi.unstubAllGlobals() }
})

test('raw HTML inspection admits space-separated attributes before parse5 creates records', async () => {
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const { checkWriterResources } = await import('../../src/pandoc/resources.js')
  const html = '<span ' + Array.from({ length: 128 }, (_, i) => 'attr' + i).join(' ') + '>word</span>'
  const ledger = createRuntimeBudget(12000)
  const document = { ...ast, blocks: [{ t: 'RawBlock', c: ['html', html] }] }
  expect(() => checkWriterResources(document, 'epub', new Map(), ledger)).toThrow(/capacity/)
  expect(ledger.ownedBytes).toBe(0)
})

test('an idle writer crash joins before reuse, and concurrent disposals await the same idle Worker', async () => {
  const manifest = (await import('../../src/pandoc/asset-manifest.json')).default
  const instances: WorkerDouble[] = []
  class WorkerDouble {
    onmessage?: (event: {data: unknown}) => void
    onerror?: () => void
    terminateCalls = 0
    joined!: () => void
    readonly join = new Promise<void>(resolve => { this.joined = resolve })
    constructor() { instances.push(this) }
    postMessage(message: {id: number}) {
      queueMicrotask(() => this.onmessage?.({data:{id:message.id, ok:true, result:{bytes:Uint8Array.of(65), mimeType:'text/markdown', stderr:'',runtimeVersion:'3.9'}}}))
    }
    terminate() { this.terminateCalls++; return this.join }
  }
  vi.stubGlobal('Worker', WorkerDouble)
  const port = createPandocAstPort({ budget, loadPandocWasm: async () => new Uint8Array(manifest.wasm.bytes) })
  try {
    await port.exportAst(ast, 'markdown', {budget})
    instances[0].onerror?.()
    expect(instances[0].terminateCalls).toBe(1)
    const next = port.exportAst(ast, 'markdown', {budget})
    expect(instances).toHaveLength(1)
    instances[0].joined()
    await next
    expect(instances).toHaveLength(2)
    const first = port.dispose(), second = port.dispose()
    let finished = false
    void second.then(() => { finished = true })
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(finished).toBe(false)
    expect(instances[1].terminateCalls).toBe(1)
    instances[1].joined()
    await Promise.all([first, second])
  } finally { for (const worker of instances) worker.joined(); await port.dispose(); vi.unstubAllGlobals() }
})

test('disposal joins every pending MathML digest before releasing the port', async () => {
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const { port, load } = setup()
  const ledger = createRuntimeBudget(1000), ownership = { accounting: ledger, retain: vi.fn() }
  const mathml = '<math/>', bytes = new TextEncoder().encode(mathml)
  const digest = await crypto.subtle.digest('SHA-256', bytes)
  const mathmlSha256 = Buffer.from(digest).toString('hex')
  const complete: Array<() => void> = []
  const hashing = vi.spyOn(crypto.subtle, 'digest').mockImplementation(() => new Promise(resolve => {
    complete.push(() => resolve(digest))
  }))
  const start = (sourceId: string) => port.convertMathMl({ sourceId, mathml, mathmlSha256, mode: 'inline' }, undefined, ownership)
  const jobs = [start('first'), start('second')].map(job => job.catch(error => error))
  const first = port.dispose(), second = port.dispose()
  let closed = false
  void second.then(() => { closed = true })
  try {
    expect(second).toBe(first)
    expect(complete).toHaveLength(2)
    expect(ledger.ownedBytes).toBe(4 * bytes.length)
    complete[0]()
    await jobs[0]
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(ledger.ownedBytes).toBe(2 * bytes.length)
    expect(closed).toBe(false)
    complete[1]()
    await second
    expect(ledger.ownedBytes).toBe(0)
    for (const error of await Promise.all(jobs)) expect(error).toMatchObject({ diagnostic: { code: 'port_disposed' } })
    expect(load).not.toHaveBeenCalled()
  } finally {
    for (const finish of complete) finish()
    await Promise.all([...jobs, first, second])
    hashing.mockRestore()
  }
})

test('rejected EventTarget signals leave no owned writer input', async () => {
  const { createRuntimeBudget } = await import('../../src/runtime-accounting.js')
  const { port, load } = setup(), ledger = createRuntimeBudget(100000)
  const signal = new EventTarget() as AbortSignal
  const ownership = { accounting: ledger, retain: vi.fn() }
  try {
    for (let i = 0; i < 2; i++) {
      await expect(port.exportAst(ast, 'markdown', { budget, signal }, ownership))
        .rejects.toMatchObject({ diagnostic: { code: 'invalid_contract' } })
      expect(ledger.ownedBytes).toBe(0)
    }
    await expect(port.convertMathMl({ sourceId: 'eq', mode: 'inline', mathml: '<math/>', mathmlSha256: '0'.repeat(64) }, signal, ownership))
      .rejects.toMatchObject({ diagnostic: { code: 'invalid_contract' } })
    expect(ledger.peakBytes).toBe(0)
    expect(load).not.toHaveBeenCalled()
  } finally { await port.dispose() }
  expect(ledger.ownedBytes).toBe(0)
})
