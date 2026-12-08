import { expect, test } from 'vitest'
import { collectAssembly, createIdmlClient, createRuntimeBudget } from '../src/index.js'
import { assemblyLimits as limits, file, zip, req } from './fixtures/assembly.js'
import { bytes, TestWorker, wasm } from './fixtures/blocking-engine.js'
import { installIdmlWorker } from '../src/worker/runtime.js'

test('the outer ZIP and each IDML have independent finite byte limits', async () => {
  const archive = zip([['a.idml', bytes]], 'x'.repeat(bytes.length))
  expect(archive.length).toBeGreaterThan(bytes.length)
  const files = [file('outer.zip', archive)]
  const exact = { ...limits, maxPackageBytes: bytes.length, maxAssemblyBytes: archive.length }
  const source = await collectAssembly(files, { limits: exact })
  try {
    const input = await source.documents[0].openInput()
    expect(input.limits).toEqual({ ...limits, maxPackageBytes: bytes.length })
    expect(input.bytes).toEqual(bytes)
  } finally { source.dispose() }
  for (const bounds of [{ ...exact, maxAssemblyBytes: archive.length - 1 },
    { ...exact, maxPackageBytes: bytes.length - 1 }, { ...limits, maxPackageBytes: bytes.length }]) {
    await expect(collectAssembly(files, { limits: bounds })).rejects.toMatchObject({ code: 'limit_exceeded' })
  }
  for (const value of [0, -1, Infinity, NaN, Number.MAX_SAFE_INTEGER + 1, null as unknown as number]) {
    await expect(collectAssembly(files, { limits: { ...exact, maxAssemblyBytes: value } }))
      .rejects.toMatchObject({ code: 'invalid_contract' })
  }
})

test('package read, retained input and transferred snapshot share one capacity', async () => {
  const accounting = createRuntimeBudget(1_000_000)
  let reads = 0
  class Observed extends Blob {
    override async arrayBuffer() { reads++; return super.arrayBuffer() }
  }
  const source = await collectAssembly([{ relativePath: 'a.idml', file: new Observed([bytes]) }], { limits, accounting })
  const index = accounting.ownedBytes
  expect(index).toBeGreaterThan(0)
  const occupied = accounting.reserve({ other: accounting.availableBytes - bytes.length + 1 })
  try {
    await expect(source.documents[0].openInput()).rejects.toThrow()
    expect(reads).toBe(0)
  } finally { occupied.release() }
  const input = await source.documents[0].openInput()
  expect(accounting.ownedBytes).toBe(index + bytes.length)
  const worker = new TestWorker()
  const client = createIdmlClient({ limits, accounting, workerFactory: () => worker })
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const envelope = 512 + 16 * 'a.idml'.length
  const passed = accounting.reserve({ other: accounting.availableBytes - envelope - bytes.length + 1 })
  try {
    await expect(client.open(input)).rejects.toThrow('transferred IDML open snapshot')
    expect(worker.requests).toHaveLength(0)
  } finally { passed.release() }
  const doc = (await client.open(input)).value
  expect(worker.requests.some(r => r.kind === 'run' && r.operation === 'open')).toBe(true)
  input.release()
  await client.release(doc)
  expect(accounting.ownedBytes).toBe(index)
  await client.dispose()
  source.dispose()
  expect(accounting.ownedBytes).toBe(0)
})

test('aggregate path and central directory reservations fail before reading the overflowing ZIP range', async () => {
  const files = [file('a.idml', bytes), file('é'.repeat(500) + '.png', Uint8Array.of(1))]
  const short = createRuntimeBudget(100_000)
  const first = await collectAssembly([files[0]], { limits, accounting: short })
  first.dispose()
  const accounting = createRuntimeBudget(short.peakBytes)
  await expect(collectAssembly(files, { limits, accounting })).rejects.toThrow('assembly path and index entries')
  expect(accounting.ownedBytes).toBe(0)
  const archive = zip([['book.idml', bytes]], 'x'.repeat(9000))
  let largest = 0
  class Observed extends Blob {
    override slice(start = 0, end = this.size) { largest = Math.max(largest, end - start); return super.slice(start,end) }
    override async arrayBuffer() { largest = Math.max(largest, this.size); return super.arrayBuffer() }
  }
  const ranges = createRuntimeBudget(8192)
  await expect(collectAssembly([{ relativePath:'a.zip', file: new Observed([archive]) }], { limits, accounting: ranges })).rejects.toThrow('ZIP range and decoded metadata')
  expect(largest).toBeLessThan(8192)
  expect(ranges.ownedBytes).toBe(0)
})

test('disposal joins a slow resource allocation before making its capacity available', async () => {
  let finish!: () => void
  const wait = new Promise<void>(resolve => { finish = resolve })
  class Held extends Blob { override async arrayBuffer() { await wait; return super.arrayBuffer() } }
  const accounting = createRuntimeBudget(1_000_000)
  const source = await collectAssembly([file('b.idml', bytes), { relativePath: 'image', file: new Held([bytes]) }],
    { limits, accounting })
  const request = req(source.manifest[0].resourceId, bytes.length)
  const read = source.resourceHost.read(request, new AbortController().signal)
  source.dispose()
  const drain = source.whenReadsSettled()
  try { expect(accounting.ownedBytes).toBeGreaterThanOrEqual(bytes.length) }
  finally { finish(); await drain }
  expect((await read).status).toBe('cancelled')
  expect(accounting.ownedBytes).toBe(0)
})

test('the opened resource manifest is captured once for charging, validation, host lookup and transfer', async () => {
  const accounting = createRuntimeBudget(1_000_000)
  let reads = 0
  const manifest = [{ resourceId: 'image', byteLength: 1, get relativePath() { return ++reads === 1 ? 'image' : 'x'.repeat(100_000) } }]
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const client = createIdmlClient({ limits, accounting, workerFactory: () => worker })
  try {
    const doc = (await client.open({ bytes, manifest, resourceHost: { read() { throw Error('unexpected read') } } })).value
    expect(reads).toBe(1)
    const open = worker.requests.find(r => r.kind === 'run' && r.operation === 'open')
    expect(open?.kind === 'run' && open.args[1]).toEqual([{ resourceId: 'image', byteLength: 1, relativePath: 'image' }])
    await client.release(doc)
  } finally { await client.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})

test('unique and repeated live resource leases share a finite budget and give capacity back upon release', async () => {
  let reads = 0
  class Observed extends Blob { override async arrayBuffer() { reads++; return super.arrayBuffer() } }
  const accounting = createRuntimeBudget(100_000)
  const source = await collectAssembly([file('a.idml', bytes), ...['a.png','b.png']
    .map(relativePath => ({ relativePath, file: new Observed([bytes]) }))], { limits, accounting })
  const tight = accounting.reserve({ other: accounting.availableBytes - 2 * bytes.length + 1 })
  const before = accounting.ownedBytes
  const signal = new AbortController().signal
  try {
    const read = (i: number) => source.resourceHost.read(req(source.manifest[i].resourceId), signal)
    const a = await read(0)
    if (a.status !== 'ok') throw Error('expected first buffer')
    expect(accounting.ownedBytes).toBe(before + bytes.length)
    for (const i of [0, 1]) await expect(read(i)).rejects.toMatchObject({ diagnostic: { code: 'limit_exceeded' } })
    expect(reads).toBe(1)
    a.release()
    const b = await read(1)
    if (b.status !== 'ok') throw Error('expected replacement buffer')
    b.release()
    expect(accounting.ownedBytes).toBe(before)
  } finally { tight.release(); source.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})

test.each([
  ['resizable', 'input properties'], ['resizable', 'manifest rows'], ['growable shared', 'manifest rows'],
] as const)('open fixes the %s package range before reading %s', async (kind, hook) => {
  const offset = 7
  const initial = offset + bytes.length
  const options = { maxByteLength: initial + 1024 }
  const Resizable = ArrayBuffer as unknown as new (size: number, opts: typeof options) => ArrayBuffer & { resize(size: number): void }
  const Growable = SharedArrayBuffer as unknown as new (size: number, opts: typeof options) => SharedArrayBuffer & { grow(size: number): void }
  const backing = kind === 'resizable' ? new Resizable(initial, options) : new Growable(initial, options)
  const grow = () => 'resize' in backing ? backing.resize(options.maxByteLength) : backing.grow(options.maxByteLength)
  const tracking = new Uint8Array(backing, offset)
  tracking.set(bytes)
  // These own properties must never be used to derive the transferable source range.
  Object.defineProperties(tracking, { byteOffset: { value: 0 }, buffer: { value: new ArrayBuffer(0) } })
  const manifest = [{ resourceId: 'image', byteLength: 1, get relativePath() {
    if (hook === 'manifest rows') grow()
    return 'image'
  } }]
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const accounting = createRuntimeBudget(1_000_000)
  const client = createIdmlClient({ limits: { ...limits, maxPackageBytes: bytes.length }, accounting, workerFactory: () => worker })
  try {
    const doc = (await client.open({ bytes: tracking, get manifest() {
      if (hook === 'input properties') grow()
      return manifest
    } })).value
    expect(backing.byteLength).toBe(initial + 1024)
    const run = worker.requests.find(r => r.kind === 'run' && r.operation === 'open')
    expect(run?.kind === 'run' && run.args[0]).toEqual(bytes)
    await client.release(doc)
  } finally { await client.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})

test('standalone inputs retain writable bytes and accounted inputs revoke their source view', async () => {
  const files = [file('book.idml', bytes)]
  const standalone = await collectAssembly(files, { limits })
  try {
    const input = await standalone.documents[0].openInput()
    const replacement = Uint8Array.of(1)
    input.bytes = replacement
    expect(input.bytes).toBe(replacement)
  } finally { standalone.dispose() }
  const accounting = createRuntimeBudget(100_000)
  const source = await collectAssembly(files, { limits, accounting })
  try {
    const first = await source.documents[0].openInput()
    expect(first.bytes).toEqual(bytes)
    first.release()
    expect(first.bytes.byteLength).toBe(0)
    const next = await source.documents[0].openInput()
    source.dispose()
    expect(next.bytes.byteLength).toBe(0)
  } finally { source.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})
