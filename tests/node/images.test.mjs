import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { once } from 'node:events'
import { readFile } from 'node:fs/promises'
import { createRequire, syncBuiltinESMExports } from 'node:module'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { inflateSync } from 'node:zlib'
import { createBrowserImageConversionPort, imageMagickAsset } from '../../dist/images/index.js'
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

// Independent PNG chunk, scanline, palette and alpha decoding for small pinned test fixtures.
function paeth(left, top, corner) {
  const delta = left + top - corner
  const distances = [Math.abs(delta - left), Math.abs(delta - top), Math.abs(delta - corner)]
  return [left, top, corner][distances.indexOf(Math.min(...distances))]
}
function png(bytes) {
  const b = Buffer.from(bytes)
  assert.equal(b.subarray(0, 8).toString('hex'), '89504e470d0a1a0a')
  const chunks = new Map()
  for (let offset = 8; offset < b.length;) {
    const size = b.readUInt32BE(offset)
    const type = b.toString('ascii', offset + 4, offset + 8)
    const payload = b.subarray(offset + 8, offset + 8 + size)
    assert.ok(size + 12 <= b.length - offset)
    assert.ok(['IHDR', 'PLTE', 'IDAT', 'IEND', 'iCCP', 'sRGB', 'gAMA', 'cHRM', 'pHYs', 'tRNS'].includes(type), type)
    const list = chunks.get(type) ?? []
    list.push(payload)
    chunks.set(type, list)
    offset += size + 12
  }
  const header = chunks.get('IHDR')[0]
  assert.equal(header[12], 0)
  const [w, h, depth, color] = [header.readUInt32BE(0), header.readUInt32BE(4), header[8], header[9]]
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[color]
  const stride = Math.ceil(w * channels * depth / 8)
  const bpp = Math.ceil(channels * depth / 8)
  const raw = inflateSync(Buffer.concat(chunks.get('IDAT')))
  assert.equal(raw.length, h * (stride + 1))
  const pixels = []
  const palette = chunks.get('PLTE')?.[0]
  const transparency = chunks.get('tRNS')?.[0]
  let previous = Buffer.alloc(stride)
  for (let y = 0; y < h; y++) {
    const offset = y * (stride + 1)
    const filter = raw[offset]
    assert.ok(filter <= 4)
    const row = Buffer.from(raw.subarray(offset + 1, offset + 1 + stride))
    for (let x = 0; x < stride; x++) {
      const left = row[x - bpp] ?? 0
      const top = previous[x]
      const corner = previous[x - bpp] ?? 0
      row[x] += [0, left, top, (left + top) >> 1, paeth(left, top, corner)][filter]
    }
    for (let x = 0; x < w; x++) {
      const at = x * channels
      const sample = depth === 8 ? row[at] : (row[Math.floor(at * depth / 8)] >> (8 - depth - (at * depth % 8))) & ((1 << depth) - 1)
      if (color === 3) pixels.push(...palette.subarray(sample * 3, sample * 3 + 3), transparency?.[sample] ?? 255)
      else if (color === 2 || color === 6) pixels.push(...row.subarray(at, at + 3), color === 6 ? row[at + 3] : 255)
      else {
        const gray = sample * 255 / ((1 << depth) - 1)
        pixels.push(gray, gray, gray, color === 4 ? row[at + 1] : 255)
      }
    }
    previous = row
  }
  const profile = chunks.get('iCCP')?.[0]
  const density = chunks.get('pHYs')?.[0]
  const icc = profile && inflateSync(profile.subarray(profile.indexOf(0) + 2))
  if (icc) {
    // A conforming reader accepts profile data only for the image's color model.
    const model = color === 0 || color === 4 ? 'GRAY' : 'RGB '
    assert.equal(icc.toString('ascii', 16, 20), model, 'ICC color model differs from the decoded PNG')
  }
  return {
    w, h, pixels, icc,
    density: density && [density.readUInt32BE(0), density.readUInt32BE(4), density[8]],
  }
}

const asGray = samples => samples.flatMap(gray => [gray, gray, gray, 255])
const grayPixels = asGray([10, 80, 155, 201, 223, 244])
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
