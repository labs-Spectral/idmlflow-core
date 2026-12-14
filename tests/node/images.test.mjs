import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { once } from 'node:events'
import { readFile } from 'node:fs/promises'
import { createRequire, syncBuiltinESMExports } from 'node:module'
import test from 'node:test'
import { deflateSync } from 'node:zlib'
import { fileURLToPath } from 'node:url'
import { png } from './fixtures/png.mjs'
import { createBrowserImageConversionPort, imageMagickAsset } from '../../dist/images/index.js'
import { createImageConversionPort } from '../../dist/images/port.js'
import { createNodeImageConversionPort } from '../../dist/node/index.js'
import { createRuntimeBudget } from '../../dist/runtime-accounting.js'

const assetPath = process.env.IDMLFLOW_IMAGE_WASM ?? fileURLToPath(new URL(import.meta.resolve('@imagemagick/magick-wasm/magick.wasm')))
const fixtures = new URL('../fixtures/images/', import.meta.url)
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const signal = () => new AbortController().signal
const policy = { recipe: 'tiff-to-png-v1', converter: 'imagemagick-wasm', converterVersion: '0.0.46', assetSha256: '9d4d47d8cce4317c8dd2c05a57d896d71d99af454ac5d2ab51b43058cee417ae' }
const load = () => readFile(assetPath)
const input = bytes => ({ bytes, sourceByteLength: bytes.length, sourceSha256: sha256(bytes), recipe: policy.recipe })
const fixture = file => readFile(new URL(file, fixtures))

const asGray = samples => samples.flatMap(gray => [gray, gray, gray, 255])
const grayPixels = asGray([10, 80, 155, 201, 223, 244])
const blackZeroSamples = [255, 0, 0, 255, 255, 0, 255, 255, 255, 0, 255, 0, 0, 0, 255, 0, 255, 0]
const rgb = [255, 0, 10, 255, 0, 255, 20, 255, 0, 30, 255, 255, 101, 102, 103, 255, 37, 19, 93, 255, 219, 39, 25, 255]

const alpha = [255, 64, 128, 230, 123, 33]
const withAlpha = pixels => pixels.map((value, i) => i % 4 === 3 ? alpha[i >> 2] : value)
const indexed = green => [255, green, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255, 255, green, 0, 255, 0, 255, 0, 255]

test('Node Worker yields original TIFF pixels, normalized orientation, ICC, and a deterministic warm result', async t => {
  let loads = 0
  const port = createNodeImageConversionPort({ loadWasm: () => { loads++; return load() } })
  t.after(() => port.dispose())
  assert.equal(loads, 0)
  const accounting = createRuntimeBudget(512 * 1024 * 1024)
  let lease
  const context = { accounting, retain(value) { lease = value } }
  const cases = [
    ['gray.tif', 3, 2, grayPixels],
    ['gray-exif-ifd13.tif', 3, 2, grayPixels],
    ['rgb.tif', 3, 2, rgb],
    ['rgb-icc.tif', 3, 2, rgb],
    ['neutral-rgb-icc.tif', 3, 2, grayPixels],
    ['rgba.tif', 3, 2, withAlpha(rgb)],
    ['rgba-icc.tif', 3, 2, withAlpha(rgb)],
    ['palette.tif', 3, 2, indexed(0)],
    ['palette-midgrid.tif', 3, 2, indexed(128)],
    ['gray-oriented-icc.tif', 2, 3, asGray([201, 10, 223, 80, 244, 155])],
    ['gray-alpha-icc.tif', 3, 2, withAlpha(grayPixels)],
    ['bitmap-black-zero.tif', 9, 2, asGray(blackZeroSamples)],
    ['bitmap-white-zero.tif', 9, 2, asGray(blackZeroSamples.map(value => 255 - value))],
    ['gray.tif', 3, 2, grayPixels],
  ]
  let firstDigest
  for (const [file, w, h, pixels] of cases) {
    const bytes = await fixture(file)
    const request = input(bytes)
    const converted = await port.convert(request, signal(), context)
    const decoded = png(converted.bytes)
    assert.deepEqual({ w: decoded.w, h: decoded.h, pixels: decoded.pixels }, { w, h, pixels }, file)
    const expectedProfile = {
      'gray-oriented-icc.tif': 'gray.icc', 'gray-alpha-icc.tif': 'gray.icc', 'rgb-icc.tif': 'rgb.icc',
      'neutral-rgb-icc.tif': 'rgb.icc', 'rgba-icc.tif': 'rgb.icc',
    }[file]
    assert.deepEqual(decoded.icc, expectedProfile && await fixture(expectedProfile))
    assert.deepEqual(decoded.density, file === 'gray-oriented-icc.tif' ? [5905, 11811, 1] : [11811, 5905, 1])
    assert.equal(converted.width, w)
    assert.equal(converted.height, h)
    assert.equal(converted.outputByteLength, converted.bytes.length)
    assert.equal(converted.outputSha256, sha256(converted.bytes))
    assert.equal(converted.sourceSha256, request.sourceSha256)
    assert.equal(sha256(bytes), request.sourceSha256)
    for (const [key, value] of Object.entries(policy)) assert.equal(converted[key], value)
    assert.ok(converted.bytes.byteOffset === 0 && converted.bytes.buffer.byteLength === converted.outputByteLength)
    const retained = accounting.ownedBytes
    lease.release()
    assert.equal(accounting.ownedBytes, retained - converted.outputByteLength)
    firstDigest ??= converted.outputSha256
    if (file === 'gray.tif') assert.equal(firstDigest, converted.outputSha256)
  }
  assert.equal(loads, 1)
  assert.ok(accounting.ownedBytes >= 256 * 1024 * 1024)
  assert.ok(accounting.peakBytes > accounting.ownedBytes)
  await port.dispose()
  assert.equal(accounting.ownedBytes, 0)
})

function syntheticPsd(compression, channels, samples, width = 3, height = 2, alpha = false) {
  const layers = 2
  const header = Buffer.alloc(34)
  header.write('8BPS')
  header.writeUInt16BE(1, 4)
  header.writeUInt16BE(channels, 12)
  header.writeUInt32BE(height, 14)
  header.writeUInt32BE(width, 18)
  header.writeUInt16BE(8, 22)
  header.writeUInt16BE(3, 24)
  // The marker and record space suffice for the PSD descriptor. Its two
  // intentionally unreadable layers would fail if passed to ImageMagick.
  const layerSection = Buffer.alloc(14 + layers * 34)
  layerSection.writeUInt32BE(layerSection.length - 4)
  layerSection.writeUInt32BE(layerSection.length - 12, 4)
  layerSection.writeInt16BE(alpha ? -layers : layers, 8)
  const method = Buffer.of(0, compression)
  let encoded = samples
  if (compression === 1) {
    const rowCount = channels * height
    const table = Buffer.alloc(2 * rowCount)
    const rows = []
    for (let i = 0; i < rowCount; i++) {
      const row = Buffer.concat([Buffer.of(width - 1), samples.subarray(width * i, width * (i + 1))])
      table.writeUInt16BE(row.length, i * 2)
      rows.push(row)
    }
    encoded = Buffer.concat([table, ...rows])
  } else if (compression === 2) {
    encoded = deflateSync(samples)
  } else if (compression === 3) {
    const predicted = Buffer.from(samples)
    for (let i = predicted.length - 1; i > 0; i--) {
      if (i % width !== 0) predicted[i] -= predicted[i - 1]
    }
    encoded = deflateSync(predicted)
  }
  const bytes = Buffer.concat([header, layerSection, method, encoded])
  return {
    ...input(bytes), recipe: 'psd-to-png-v1', width, height,
    psdComposite: { layerSectionOffset: header.length, compositeOffset: header.length + layerSection.length,
      layerCount: layers, alpha },
  }
}

test('actual Worker selects only saved PSD composite planes for raw, PackBits, ZIP and ZIP prediction', async t => {
  const codec = createNodeImageConversionPort({ loadWasm: load })
  t.after(() => codec.dispose())
  const pixels = [10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255,
    100, 110, 120, 255, 130, 140, 150, 255, 160, 170, 180, 255]
  const masks = Buffer.from([0, 255, 0, 127, 127, 0])
  const planes = Buffer.from([0, 1, 2].flatMap(channel => pixels.filter((_, i) => i % 4 === channel)))
  for (const compression of [0, 1, 2, 3]) {
    const request = syntheticPsd(compression, 5, Buffer.concat([planes, masks, masks]))
    const converted = await codec.convert(request, signal())
    const result = png(converted.bytes)
    assert.deepEqual({ w: result.w, h: result.h, pixels: result.pixels }, { w: 3, h: 2, pixels })
    assert.equal(converted.sourceSha256, request.sourceSha256)
    assert.equal(converted.recipe, 'psd-to-png-v1')
  }
  const transparent = syntheticPsd(3, 5, Buffer.concat([
    Buffer.of(245, 255, 128, 255, 185, 255),
    Buffer.of(255, 245, 128, 255, 200, 255),
    Buffer.of(255, 255, 128, 255, 215, 255),
    Buffer.of(255, 255, 128, 0, 200, 0),
    masks,
  ]), 3, 2, true)
  const decoded = png((await codec.convert(transparent, signal())).bytes)
  assert.deepEqual(decoded.pixels.filter((_, i) => i % 4 === 3), [255, 255, 128, 0, 200, 0])
})

test('PSD rejects layer, decompression and PNG byte overflows, then retries on the same port', async t => {
  const samples = Buffer.alloc(18, 20)
  let loads = 0
  const blocked = createNodeImageConversionPort({ limits: { maxPsdLayers: 1 }, loadWasm: () => { loads++; return load() } })
  t.after(() => blocked.dispose())
  await assert.rejects(blocked.convert(syntheticPsd(0, 3, samples), signal()), { reason: 'budget', message: /layer count/ })
  assert.equal(loads, 0)

  const codec = createNodeImageConversionPort({ loadWasm: load })
  t.after(() => codec.dispose())
  await assert.rejects(codec.convert(syntheticPsd(2, 3, Buffer.alloc(4 * 1024 * 1024), 1, 1), signal()),
    { reason: 'decode', message: /expands beyond/ })
  const tinyOutput = createNodeImageConversionPort({ limits: { maxOutputBytes: 40 }, loadWasm: load })
  t.after(() => tinyOutput.dispose())
  await assert.rejects(tinyOutput.convert(syntheticPsd(0, 3, samples), signal()), { reason: 'budget' })
  const result = png((await codec.convert(syntheticPsd(2, 3, samples), signal())).bytes)
  assert.deepEqual(result.pixels, asGray(Array(6).fill(20)))
})

test('a PSD Worker deadline is recoverable only after retirement, with immediate reuse', { timeout: 6_000 }, async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  let releaseFirstWorker
  let startedRetirement
  let startedConversion
  const retiring = new Promise(resolve => { startedRetirement = resolve })
  const posted = new Promise(resolve => { startedConversion = resolve })
  let created = 0
  const codec = createImageConversionPort({ loadWasm: load, limits: { timeoutMs: 750 } }, () => {
    const first = ++created === 1
    const worker = new EventTarget()
    return Object.assign(worker, {
      postMessage({ id }) {
        if (first) startedConversion()
        else queueMicrotask(() => worker.dispatchEvent(new MessageEvent('message', {
          data: { id, ok: true, width: 3, height: 2, bytes: Uint8Array.of(1, 2, 3) },
        })))
      },
      terminate() {
        if (first) return new Promise(resolve => {
          releaseFirstWorker = resolve
          startedRetirement()
        })
      },
    })
  })
  t.after(async () => { releaseFirstWorker?.(); await codec.dispose() })
  const request = syntheticPsd(0, 3, Buffer.alloc(18))
  let settled = false
  const attempt = codec.convert(request, signal()).finally(() => { settled = true })
  const refused = assert.rejects(attempt, { name: 'ImageConversionRefusal', reason: 'timeout' })
  await posted
  t.mock.timers.tick(750)
  await retiring
  assert.equal(settled, false)
  releaseFirstWorker()
  await refused
  const result = await codec.convert(request, signal())
  assert.equal(result.recipe, 'psd-to-png-v1')
  assert.equal(created, 2)
})

test('an uncooperative PSD asset loader still times out as an infrastructure error', async t => {
  let settle
  const codec = createNodeImageConversionPort({
    limits: { timeoutMs: 25 },
    loadWasm: () => new Promise(resolve => { settle = resolve }),
  })
  t.after(async () => { settle?.(new Uint8Array()); await codec.dispose() })
  const request = syntheticPsd(0, 3, Buffer.alloc(18))
  await assert.rejects(codec.convert(request, signal()), { name: 'TimeoutError' })
  await assert.rejects(codec.convert(request, signal()), /active conversion/)
  settle(new Uint8Array())
})

test('rejects corrupted and short assets, then accepts verified offset views without mutating loaders', async t => {
  const correct = await load()
  const sharedBacking = new Uint8Array(correct.length + 4)
  sharedBacking.set(correct, 2)
  const corrupt = Buffer.from(correct)
  corrupt[corrupt.length - 1] ^= 1
  const supplies = [corrupt, correct.subarray(1), sharedBacking.subarray(2, -2)]
  const port = createNodeImageConversionPort({ loadWasm: async () => supplies.shift() })
  t.after(() => port.dispose())
  const request = input(await fixture('gray.tif'))
  await assert.rejects(port.convert(request, signal()), /SHA-256/i)
  await assert.rejects(port.convert(request, signal()), /length/i)
  assert.equal((await port.convert(request, signal())).assetSha256, imageMagickAsset.wasm.sha256)
  assert.equal(sha256(sharedBacking.subarray(2, -2)), policy.assetSha256)
})

test('captures source bytes before a caller can mutate them during asset loading', async t => {
  const source = await fixture('gray.tif')
  const port = createNodeImageConversionPort({ loadWasm: async () => { source.fill(0); return await load() } })
  t.after(() => port.dispose())
  assert.deepEqual(png((await port.convert(input(source), signal())).bytes).pixels, grayPixels)
})

test('actual Worker codec refuses an over-budget PNG and supports a fresh conversion', async t => {
  const port = createNodeImageConversionPort({ loadWasm: load, limits: { maxOutputBytes: 128 } })
  t.after(() => port.dispose())
  await assert.rejects(port.convert(input(await fixture('gray-oriented-icc.tif')), signal()), /output.*limit/i)
  assert.deepEqual(png((await port.convert(input(await fixture('gray.tif')), signal())).bytes).pixels, grayPixels)
})

test('timeout cancels the loader signal and allows retry after the late result settles', async t => {
  let seen
  let loading
  let calls = 0
  const port = createNodeImageConversionPort({
    limits: { timeoutMs: 25 },
    loadWasm: observed => {
      if (++calls === 2) return Promise.resolve(new Uint8Array())
      seen = observed
      return new Promise(resolve => { loading = resolve })
    },
  })
  t.after(() => port.dispose())
  const first = await fixture('gray.tif')
  await assert.rejects(port.convert(input(first), signal()), { name: 'TimeoutError' })
  assert.ok(seen.aborted)
  loading(new Uint8Array())
  await new Promise(resolve => setImmediate(resolve))
  await assert.rejects(port.convert(input(first), signal()), /length/i)
})

test('browser port reports worker refusal and retries in a clean generation', async t => {
  let loads = 0
  const port = createBrowserImageConversionPort({
    loadWasm: () => { loads++; return load() },
  })
  t.after(() => port.dispose())
  const request = input(await fixture('gray.tif'))
  // Node has no global DOM Worker. The browser adapter must not touch it at construction.
  assert.equal(loads, 0)
  await assert.rejects(port.convert(request, signal()), /Worker is not defined/i)
  await assert.rejects(port.convert(request, signal()), /Worker is not defined/i)
  assert.equal(loads, 2)
})

async function noisyTiff() {
  const width = 3400, height = 2900
  const template = await fixture('rgb.tif')
  const header = template.subarray(0, -18)
  const bytes = Buffer.alloc(header.length + width * height * 3)
  bytes.set(header)
  for (let row = 0; row < header.readUInt16BE(8); row++) {
    const at = 10 + row * 12
    const tag = bytes.readUInt16BE(at)
    if (tag === 256) bytes.writeUInt32BE(width, at + 8)
    if (tag === 257 || tag === 278) bytes.writeUInt32BE(height, at + 8)
    if (tag === 279) bytes.writeUInt32BE(width * height * 3, at + 8)
  }
  let noise = 123456789
  for (let i = header.length; i < bytes.length; i++) {
    noise = (Math.imul(1664525, noise) + 1013904223) >>> 0
    bytes[i] = noise >>> 24
  }
  return bytes
}

test('aborts actual CPU work, waits for thread retirement, and converts again', {
  skip: Number(process.versions.node.split('.')[0]) < 24 ? 'Worker.cpuUsage is exercised on the Node 24 qualification runtime' : false,
  timeout: 12_000,
}, async t => {
  const threads = createRequire(import.meta.url)('node:worker_threads')
  const Worker = threads.Worker
  const created = []
  threads.Worker = class extends Worker {
    constructor(...args) { super(...args); created.push(this) }
  }
  syncBuiltinESMExports()
  const port = createNodeImageConversionPort({ loadWasm: load })
  t.after(async () => {
    threads.Worker = Worker
    syncBuiltinESMExports()
    await port.dispose()
  })
  const accounting = createRuntimeBudget(512 * 1024 * 1024)
  let retained
  const context = { accounting, retain(value) { retained = value } }
  const request = input(await fixture('gray.tif'))
  await port.convert(request, signal(), context)
  retained.release()
  retained = undefined
  const [thread] = created
  const before = await thread.cpuUsage()
  const controller = new AbortController()
  const noisy = input(await noisyTiff())
  let settled = false
  const converting = port.convert(noisy, controller.signal, context).finally(() => { settled = true })
  const cancelled = assert.rejects(converting, { name: 'AbortError' })
  const deadline = performance.now() + 6000
  let used
  do {
    await new Promise(resolve => setTimeout(resolve, 3))
    used = await thread.cpuUsage(before)
    assert.ok(!settled && performance.now() < deadline, 'Expected a still-running CPU-bound conversion')
  } while (used.user < 20_000)
  const exited = once(thread, 'exit')
  controller.abort()
  await cancelled
  assert.equal(retained, undefined)
  const [code] = await exited
  assert.equal(code, 1)
  assert.equal(thread.threadId, -1)
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(accounting.ownedBytes, 0)
  await port.convert(request, signal(), context)
  assert.equal(created.length, 2)
  retained.release()
  await port.dispose()
  assert.equal(accounting.ownedBytes, 0)
  t.diagnostic('Observed at least ' + used.user + ' µs of warm Worker CPU before abort')
})

for (const deferred of [false, true]) {
  test('cancellation ' + (deferred ? 'just after' : 'during') + ' output handoff releases the unpublished lease', async t => {
    const port = createNodeImageConversionPort({ loadWasm: load })
    t.after(() => port.dispose())
    const accounting = createRuntimeBudget(512 * 1024 * 1024)
    const controller = new AbortController()
    const request = input(await fixture('gray.tif'))
    await assert.rejects(port.convert(request, controller.signal, {
      accounting,
      retain() {
        if (deferred) queueMicrotask(() => controller.abort())
        else controller.abort()
      },
    }), { name: 'AbortError' })
    await port.dispose()
    assert.equal(accounting.ownedBytes, 0)
  })
}

test('only admitted numeric controls cross the thread transport', async t => {
  const port = createNodeImageConversionPort({ loadWasm: load, limits: { maxPixels: 6, foreign() {} } })
  t.after(() => port.dispose())
  const result = await port.convert(input(await fixture('gray.tif')), signal())
  assert.deepEqual(png(result.bytes).pixels, grayPixels)
})

test('retires the warm worker before acquiring an asset for a different accounting owner', async t => {
  const first = createRuntimeBudget(512 * 1024 * 1024)
  const second = createRuntimeBudget(512 * 1024 * 1024)
  let loads = 0
  const port = createNodeImageConversionPort({
    loadWasm: () => {
      if (++loads === 2) assert.equal(first.ownedBytes, 0)
      return load()
    },
  })
  t.after(() => port.dispose())
  const source = input(await fixture('gray.tif'))
  for (const accounting of [first, second]) {
    const result = await port.convert(source, signal(), { accounting, retain(lease) { lease.release() } })
    assert.deepEqual(png(result.bytes).pixels, grayPixels)
    assert.ok(accounting.ownedBytes >= 256 * 1024 * 1024)
  }
  assert.equal(loads, 2)
  await port.dispose()
  assert.equal(first.ownedBytes, 0)
  assert.equal(second.ownedBytes, 0)
})

test('dispose called by the first reservation joins admission before any asset or PNG is acquired', async t => {
  let loads = 0, acquisitions = 0, outputs = 0
  const port = createNodeImageConversionPort({ loadWasm: () => { loads++; return load() } })
  t.after(() => port.dispose())
  const budget = createRuntimeBudget(512 * 1024 * 1024)
  let completion
  const accounting = {
    reserve(charges) {
      if (++acquisitions === 1) completion = port.dispose()
      return budget.reserve(charges)
    },
    offer: budget.offer.bind(budget),
  }
  const request = input(await fixture('gray.tif'))
  const converting = port.convert(request, signal(), { accounting, retain() { outputs++ } })
  await assert.rejects(converting, { name: 'AbortError' })
  assert.ok(completion)
  await completion
  await port.dispose()
  assert.deepEqual({ loads, acquisitions, outputs, owned: budget.ownedBytes }, { loads: 0, acquisitions: 1, outputs: 0, owned: 0 })
})

test('a nested conversion in the first accounting hook cannot read its input', async t => {
  const port = createNodeImageConversionPort({ loadWasm: load })
  t.after(() => port.dispose())
  const request = input(await fixture('gray.tif'))
  const budget = createRuntimeBudget(512 * 1024 * 1024)
  let nested, attempted = false
  const accounting = {
    reserve(charges) {
      if (!attempted) {
        attempted = true
        nested = assert.rejects(port.convert({ ...request, get bytes() { throw new Error('Nested admission read the bytes') } }, signal()), /active/i)
        void nested.catch(() => {})
      }
      return budget.reserve(charges)
    },
    offer: budget.offer.bind(budget),
  }
  const result = await port.convert(request, signal(), { accounting, retain(lease) { lease.release() } })
  await nested
  assert.deepEqual(png(result.bytes).pixels, grayPixels)
})
