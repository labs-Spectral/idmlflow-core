import { expect, test } from 'vitest'
import { createBrowserRuntime, createQualifiedBrowserRuntime } from '../src/index.js'
import pandoc from '../src/pandoc/asset-manifest.json' with { type: 'json' }
import { createRuntimeBudget, validateRuntimeProfile } from '../src/runtime-profile.js'
import idml from '../src/wasm/asset-manifest.json' with { type: 'json' }
import profiles from '../src/runtime-calibration.json' with { type: 'json' }

const MiB = 1024 * 1024
const assetBytes = 2 * idml.files['idmlflow_bg.wasm'].bytes + 3 * pandoc.wasm.bytes
const browserConfig = {
  limits: profiles.cli.engine,
  budget: profiles.cli.pandoc,
  wasmAssetUrl: new URL('http://localhost/unused'),
  loadPandocWasm: async () => {
    throw Error('unexpected writer')
  },
}
const smallerHost = { idmlHeapBytes: 1 * MiB, pandocHeapBytes: 96 * MiB, maxSharedBytes: 300 * MiB }
const largerHost = { idmlHeapBytes: 20 * MiB, pandocHeapBytes: 160 * MiB, maxSharedBytes: 480 * MiB }
const invalidBytes = [NaN, Infinity, -Infinity, 0, -1, 0.5, Number.MAX_SAFE_INTEGER + 1, null as unknown as number]

test('the legacy constructor attests the exact profile and uses its two heap allowances', async () => {
  const profile = profiles.browser
  expect(() => validateRuntimeProfile(profile)).not.toThrow()
  for (const [field, value] of Object.entries(profile)) {
    const changed = { ...profile, [field]: typeof value === 'number' ? value + 1 : value + 'x' }
    expect(() => validateRuntimeProfile(changed), field).toThrow()
    expect(() => createQualifiedBrowserRuntime({ ...browserConfig, profile: changed }), field).toThrow()
  }
  const runtime = createQualifiedBrowserRuntime({ ...browserConfig, profile, maxHeapBytes: 1 })
  try {
    expect(runtime.ownedBytes).toBe(assetBytes + profile.idmlHeapBytes + profile.pandocHeapBytes)
  } finally {
    await runtime.dispose()
  }
  expect(runtime.ownedBytes).toBe(0)
})

test.each([smallerHost, largerHost])('reserves the specified heaps with host policy %o', async (hostPolicy) => {
  const runtime = createBrowserRuntime({ ...browserConfig, hostPolicy })
  try {
    expect(runtime.ownedBytes).toBe(assetBytes + hostPolicy.idmlHeapBytes + hostPolicy.pandocHeapBytes)
  } finally {
    await runtime.dispose()
  }
  expect(runtime.ownedBytes).toBe(0)
})

test.each(invalidBytes)('rejects invalid host capacity %s before shared-cap arithmetic', (invalid) => {
  for (const key of ['idmlHeapBytes', 'pandocHeapBytes', 'maxSharedBytes'] as const) {
    const hostPolicy = { ...smallerHost, [key]: invalid }
    expect(() => createBrowserRuntime({ ...browserConfig, hostPolicy })).toThrow(
      expect.objectContaining({ diagnostic: expect.objectContaining({ code: 'invalid_contract' }) }),
    )
  }
})

test.each(invalidBytes)('rejects invalid shared override %s through both constructors', (maxSharedBytes) => {
  const diagnostic = expect.objectContaining({ diagnostic: expect.objectContaining({ code: 'invalid_contract' }) })
  expect(() => createQualifiedBrowserRuntime({ ...browserConfig, profile: profiles.browser, maxSharedBytes })).toThrow(diagnostic)
  expect(() => createBrowserRuntime({ ...browserConfig, hostPolicy: smallerHost, maxSharedBytes })).toThrow(diagnostic)
})

test('the shared override can only tighten the selected policy', async () => {
  const baseline = assetBytes + smallerHost.idmlHeapBytes + smallerHost.pandocHeapBytes
  const runtime = createBrowserRuntime({ ...browserConfig, hostPolicy: smallerHost, maxSharedBytes: baseline })
  try {
    expect(runtime.ownedBytes).toBe(baseline)
    await expect(runtime.convert([], { name: 'Body' }, { format: 'docx' })).rejects.toMatchObject({
      diagnostic: { code: 'limit_exceeded', phase: 'pandoc.resources' },
    })
  } finally {
    await runtime.dispose()
  }
  const diagnostic = expect.objectContaining({ diagnostic: expect.objectContaining({ code: 'limit_exceeded' }) })
  expect(() => createBrowserRuntime({ ...browserConfig, hostPolicy: smallerHost, maxSharedBytes: baseline - 1 })).toThrow(diagnostic)
  expect(() => createBrowserRuntime({
    ...browserConfig,
    hostPolicy: { ...smallerHost, maxSharedBytes: baseline - 1 },
    maxSharedBytes: baseline,
  })).toThrow(diagnostic)
})

test('captures host settings once and uses the policy as its heap authority', async () => {
  let reads = 0
  const config = {
    ...browserConfig,
    hostPolicy: {
      ...smallerHost,
      get idmlHeapBytes() {
        return ++reads === 1 ? smallerHost.idmlHeapBytes : NaN
      },
    },
    get maxHeapBytes(): never {
      throw Error('unexpected standalone heap override')
    },
  }
  const runtime = createBrowserRuntime(config)
  try {
    expect(reads).toBe(1)
    expect(runtime.ownedBytes).toBe(assetBytes + smallerHost.idmlHeapBytes + smallerHost.pandocHeapBytes)
  } finally {
    await runtime.dispose()
  }
})

test('admits independent larger engine and Pandoc ceilings through both constructors', async () => {
  const config = {
    ...browserConfig,
    limits: { ...browserConfig.limits, maxPackageBytes: browserConfig.limits.maxPackageBytes + 5 * MiB, maxArtifactBytes: browserConfig.limits.maxArtifactBytes + 32 * MiB },
    budget: { ...browserConfig.budget, maxInputBytes: browserConfig.budget.maxInputBytes + 8 * MiB, maxOutputBytes: browserConfig.budget.maxOutputBytes + 64 * MiB },
  }
  const runtime = createQualifiedBrowserRuntime({ ...config, profile: profiles.browser })
  try {
    const general = createBrowserRuntime({ ...config, hostPolicy: largerHost })
    await general.dispose()
  } finally {
    await runtime.dispose()
  }
})

test('keeps the engine and Pandoc limit validators', () => {
  expect(() => createBrowserRuntime({
    ...browserConfig, hostPolicy: smallerHost, limits: { ...browserConfig.limits, maxEntries: Infinity },
  })).toThrow(expect.objectContaining({ code: 'invalid_contract' }))
  expect(() => createBrowserRuntime({
    ...browserConfig, hostPolicy: smallerHost, budget: { ...browserConfig.budget, maxInputBytes: Infinity },
  })).toThrow(expect.objectContaining({ diagnostic: expect.objectContaining({ code: 'invalid_contract' }) }))
})

test('two_worker_budget_counts_copies', () => {
  const budget = createRuntimeBudget(100)
  const idml = budget.reserve({ 'IDML heap': 50, source: 5 })
  const writer = budget.reserve({ 'Pandoc heap': 30, 'VFS file copy': 15 })
  expect(budget.ownedBytes).toBe(100)
  expect(() => budget.reserve({ 'reference snapshot': 1 })).toThrow()
  writer.release()
  writer.release()
  expect(budget.ownedBytes).toBe(55)
  expect(() => budget.reserve({ 'Pandoc heap': 30, 'reference snapshot': 16 })).toThrow()
  idml.release()
  expect(budget.ownedBytes).toBe(0)
  expect(budget.peakBytes).toBe(100)
})

test('a failed batch reservation leaves capacity and peak ownership intact', () => {
  const budget = createRuntimeBudget(70)
  const baseline = budget.reserve({ heap: 20 })
  expect(() => budget.reserve({ worker: 40, copy: 11 })).toThrow()
  expect(budget.ownedBytes).toBe(20)
  expect(budget.peakBytes).toBe(20)
  expect(budget.availableBytes).toBe(50)
  const lease = budget.reserve({ worker: 40, copy: 10 })
  expect(budget.availableBytes).toBe(0)
  expect(() => lease.grow('extra copy', 1)).toThrow()
  expect(budget.ownedBytes).toBe(70)
  lease.release()
  baseline.release()
  expect(budget.availableBytes).toBe(70)
})

test('a released lease cannot grow or acquire new ownership', () => {
  const budget = createRuntimeBudget(70)
  const lease = budget.reserve({ heap: 20 })
  lease.release()
  lease.release()
  expect(() => lease.grow('late copy', 15)).toThrow()
  expect(() => lease.grow('late zero-byte copy', 0)).toThrow()
  expect(budget.ownedBytes).toBe(0)
  expect(budget.peakBytes).toBe(20)
})

test('refuses expanded input before starting either Worker', async () => {
  const { createQualifiedBrowserRuntime } = await import('../src/qualified-browser.js')
  const { zip, file } = await import('./fixtures/assembly.js')
  const { bytes } = await import('./fixtures/blocking-engine.js')
  const engine = { ...profiles.cli.engine, maxExpandedBytes: 425984 }
  const archive = zip([
    ['Book.idml', bytes],
    ['Links/large.png', new Uint8Array(engine.maxExpandedBytes + 1)],
  ])
  expect(archive.byteLength).toBeLessThan(8192)
  const runtime = createQualifiedBrowserRuntime({
    profile: profiles.browser,
    limits: engine,
    budget: profiles.cli.pandoc,
    wasmAssetUrl: new URL('http://localhost/unused'),
    loadPandocWasm: async () => {
      throw Error('unexpected writer')
    },
  })
  try {
    await expect(
      runtime.convert([file('small.zip', archive)], { name: 'Body' }, { format: 'docx' }),
    ).rejects.toMatchObject({ code: 'limit_exceeded', phase: 'assembly' })
  } finally {
    await runtime.dispose()
  }
  expect(runtime.ownedBytes).toBe(0)
})

test('the installed SDK exposes the exact published CLI and two-Worker profiles', async () => {
  const sdk = await import('../src/index.js')
  const expected = await import('./fixtures/runtime-profiles.json', { with: { type: 'json' } })
  expect(sdk.runtimeProfiles).toEqual({ schemaVersion: 1, browser: profiles.browser, cli: expected.default.cli })
})

test('captures and charges variable requests and source descriptors before asynchronous use', async () => {
  const { createQualifiedBrowserRuntime } = await import('../src/qualified-browser.js')
  const config = {
    profile: profiles.browser,
    limits: profiles.cli.engine,
    budget: profiles.cli.pandoc,
    wasmAssetUrl: new URL('http://localhost/unused'),
    loadPandocWasm: async () => new Uint8Array(),
  }
  let profileReads = 0
  const runtime = createQualifiedBrowserRuntime({
    ...config,
    get profile() {
      return ++profileReads === 1 ? profiles.browser : { ...profiles.browser, idmlHeapBytes: 1 }
    },
  })
  let paths = 0,
    blobs = 0
  const file = {
    get relativePath() {
      paths++
      return 'unused.txt'
    },
    get file() {
      blobs++
      return new Blob(['a'])
    },
  }
  await expect(runtime.convert([file], { name: 'm' }, { format: 'docx' })).rejects.toMatchObject({
    code: 'missing_document',
  })
  const admitted = runtime.peakBytes
  await runtime.dispose()
  expect({ profileReads, paths, blobs }).toEqual({ profileReads: 1, paths: 1, blobs: 1 })
  for (const [mapping, target, source] of [
    [{ name: 'm'.repeat(512) }, { format: 'docx' } as const, file],
    [
      { name: 'm' },
      { format: 'docx', metadata: { title: { kind: 'MetaString', value: 'm'.repeat(512) } } } as const,
      file,
    ],
    [
      { name: 'm' },
      { format: 'docx' } as const,
      { relativePath: 'x'.repeat(512) + '.txt', file: new Blob(['a']) },
    ],
  ] as const) {
    const small = createQualifiedBrowserRuntime({ ...config, maxSharedBytes: admitted })
    await expect(small.convert([source], mapping, target)).rejects.toMatchObject({
      diagnostic: { code: 'limit_exceeded' },
    })
    await small.dispose()
    expect(small.ownedBytes).toBe(0)
  }
})

test('request charging matches escaped UTF-8 JSON including lone surrogates', async () => {
  const { snapshotJson } = await import('../src/pandoc/budget.js')
  const data = { text: '"\\\b\t\n\f\r\u0000\u0001\u007fΖЖ中😀\ud855X\udfff', list: [true, null, -4] }
  const expected = new TextEncoder().encode(JSON.stringify(data)).length
  let charged = 0
  const got = snapshotJson(data, profiles.cli.pandoc, (size) => (charged += size))
  expect(got.bytes).toBe(expected)
  expect(charged).toBe(expected)
})

test.each(['maxPackageBytes', 'maxMediaCacheBytes', 'maxArtifactBytes'] as const)('raising only %s leaves a resource-free source job unchanged', async key => {
  async function run(value: number) {
    const runtime = createBrowserRuntime({ ...browserConfig, hostPolicy: largerHost, limits: { ...browserConfig.limits, [key]: value } })
    try {
      await expect(runtime.convert([{ relativePath: 'book.txt', file: new Blob(['tiny']) }], { name: 'body' }, { format: 'docx' }))
        .rejects.toMatchObject({ code: 'missing_document' })
      return runtime.peakBytes
    } finally { await runtime.dispose(); expect(runtime.ownedBytes).toBe(0) }
  }
  expect(await run(browserConfig.limits[key])).toBe(await run(100_000_000))
})

test('the runtime applies its host-only outer ZIP bound before opening any document', async () => {
  const { file, zip } = await import('./fixtures/assembly.js')
  const { bytes } = await import('./fixtures/blocking-engine.js')
  const archive = zip([['a.idml', bytes], ['b.idml', bytes]], 'x'.repeat(bytes.length))
  for (const constructor of [
    (maxAssemblyBytes: number) => createBrowserRuntime({ ...browserConfig, hostPolicy: largerHost,
      limits: { ...browserConfig.limits, maxPackageBytes: bytes.length }, assemblyLimits: { maxAssemblyBytes } }),
    (maxAssemblyBytes: number) => createQualifiedBrowserRuntime({ ...browserConfig, profile: profiles.browser,
      limits: { ...browserConfig.limits, maxPackageBytes: bytes.length }, assemblyLimits: { maxAssemblyBytes } }),
  ]) {
    expect(() => constructor(Infinity)).toThrow()
    for (const size of [archive.length - 1, archive.length]) {
      const runtime = constructor(size)
      try {
        const job = runtime.convert([file('books.zip', archive)], { name: 'Body' }, { format: 'docx' })
        if (size === archive.length) await expect(job).rejects.toMatchObject({ message: 'Select one document per conversion' })
        else await expect(job).rejects.toMatchObject({ code: 'limit_exceeded', phase: 'assembly' })
      } finally { await runtime.dispose(); expect(runtime.ownedBytes).toBe(0) }
    }
  }
})

test('an unconfirmed Worker termination keeps its runtime and transferred-open reservations', async () => {
  const { file } = await import('./fixtures/assembly.js')
  const { bytes, TestWorker } = await import('./fixtures/blocking-engine.js')
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'Worker')
  let sent!: () => void
  const entered = new Promise<void>(resolve => { sent = resolve })
  class FailingJoin extends TestWorker {
    override postMessage(...args: Parameters<typeof TestWorker.prototype.postMessage>) { super.postMessage(...args); sent() }
    override terminate() { return Promise.reject(new Error('unconfirmed exit')) }
  }
  Object.defineProperty(globalThis, 'Worker', { configurable: true, value: FailingJoin })
  const runtime = createBrowserRuntime({ ...browserConfig, hostPolicy: largerHost })
  const baseline = runtime.ownedBytes
  try {
    const abort = new AbortController()
    const job = runtime.convert([file('book.idml', bytes)], { name: 'Body' }, { format: 'docx' }, { signal: abort.signal })
    await entered
    abort.abort()
    await expect(job).rejects.toMatchObject({ code: 'worker_failed' })
    await expect(runtime.dispose()).rejects.toMatchObject({ code: 'worker_failed' })
    expect(runtime.ownedBytes).toBeGreaterThanOrEqual(baseline + bytes.length)
  } finally {
    if (previous) Object.defineProperty(globalThis, 'Worker', previous)
    else Reflect.deleteProperty(globalThis, 'Worker')
  }
})

test('runtime image configuration forwards limits and rejects a caller port before reading files', async () => {
  const config = { ...browserConfig, profile: profiles.browser, loadImageMagickWasm: async () => new Uint8Array() }
  expect(() => createQualifiedBrowserRuntime({ ...config, imageConversionLimits: { maxPixels: 0 } })).toThrow(/image conversion limit/)
  expect(() => createBrowserRuntime({ ...browserConfig, hostPolicy: largerHost, imageConversionLimits: {} })).toThrow(/require.*loader/)
  const runtime = createQualifiedBrowserRuntime(config)
  const caller = { convert() { throw Error('unexpected conversion') }, dispose() { throw Error('caller owns port') } }
  try {
    await expect(runtime.convert([], {}, { format: 'markdown' }, { imageConversion: caller })).rejects.toThrow(/caller-owned image port/)
  } finally { await runtime.dispose() }
  expect(runtime.ownedBytes).toBe(0)
})

test('qualified runtime reads inherited configuration and mixed image loader getters once', async () => {
  const supplied = { ...browserConfig, profile: profiles.browser, maxSharedBytes: profiles.browser.maxSharedBytes,
    assemblyLimits: { maxAssemblyBytes: 4096 }, loadImageMagickWasm: async () => new Uint8Array(),
    imageConversionLimits: { maxPixels: 4096 } }
  class Settings {}
  for (const mixed of [false, true]) {
    const instance = new Settings()
    const reads = new Map<string, number>()
    for (const [field, value] of Object.entries(supplied)) {
      Object.defineProperty(mixed && field !== 'loadImageMagickWasm' ? instance : Settings.prototype, field, {
        enumerable: true, configurable: true, get() { reads.set(field, (reads.get(field) ?? 0) + 1); return value },
      })
    }
    const runtime = createQualifiedBrowserRuntime(instance as typeof supplied)
    try {
      const caller = { convert() { throw Error('unexpected conversion') }, async dispose() {} }
      await expect(runtime.convert([], {}, { format: 'markdown' }, { imageConversion: caller })).rejects.toThrow(/caller-owned image port/)
      for (const field of Object.keys(supplied)) expect(reads.get(field), field).toBe(1)
    } finally { await runtime.dispose() }
  }
})

test('browser runtime refuses an invalid media directory before inspecting assembly files', async () => {
  const runtime = createBrowserRuntime({ ...browserConfig, hostPolicy: smallerHost })
  const baseline = runtime.ownedBytes
  const files = new Proxy([], { get() { throw Error('unexpected assembly inspection') } })
  try {
    for (const value of [null, 'media/', true]) {
      let reads = 0
      const options = Object.create({ get markdownMediaDirectory() { reads++; return value } })
      await expect(runtime.convert(files, {}, { format: 'docx' }, options)).rejects.toMatchObject({ diagnostic: { code: 'invalid_contract' } })
      expect(reads).toBe(1)
      expect(runtime.ownedBytes).toBe(baseline)
    }
  } finally { await runtime.dispose() }
  expect(runtime.ownedBytes).toBe(0)
})
