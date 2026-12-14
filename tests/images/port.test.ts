import { readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { expect, test } from 'vitest'
import { createBrowserImageConversionPort } from '../../src/images/index.js'
import { createRuntimeBudget } from '../../src/runtime-accounting.js'
import type { ImageConversionInput } from '../../src/images/types.js'

const gray = readFileSync(new URL('../fixtures/images/gray.tif', import.meta.url))
function input(bytes = gray): ImageConversionInput {
  return { bytes, sourceByteLength: bytes.length, sourceSha256: createHash('sha256').update(bytes).digest('hex'), recipe: 'tiff-to-png-v1' }
}
const signal = () => new AbortController().signal

test('an idle port acquires neither worker nor asset', async () => {
  const port = createBrowserImageConversionPort({ loadWasm: async () => { throw new Error('Unexpected asset acquisition') } })
  await port.dispose()
  await expect(port.convert(input(), signal())).rejects.toThrow(/disposed/i)
})

test('rejects empty and ordinary compatible inputs before calling the loader', async () => {
  let loads = 0
  const port = createBrowserImageConversionPort({ loadWasm: async () => { loads++; return new Uint8Array() } })
  await expect(port.convert(input(Buffer.alloc(0)), signal())).rejects.toThrow()
  await expect(port.convert(input(Buffer.from('89504e470d0a1a0a', 'hex')), signal())).rejects.toThrow()
  expect(loads).toBe(0)
  await port.dispose()
})

test('rejects wrong source length and hash before calling the loader', async () => {
  let loads = 0
  const port = createBrowserImageConversionPort({ loadWasm: async () => { loads++; return new Uint8Array() } })
  await expect(port.convert({ ...input(), sourceByteLength: 1 }, signal())).rejects.toThrow(/length/i)
  await expect(port.convert({ ...input(), sourceSha256: '0'.repeat(64) }, signal())).rejects.toThrow(/SHA-256/i)
  expect(loads).toBe(0)
  await port.dispose()
})

test.each([
  ['multipage.tif', /image director/i],
  ['precision16.tif', /precision/i],
  ['palette-mixed-precision.tif', /palette.*precision/i],
  ['float.tif', /unsigned/i],
  ['separated.tif', /four.*channels/i],
  ['named-inks.tif', /ink separations/i],
  ['cmyk-unprofiled.tif', /requires an embedded CMYK ICC profile/i],
  ['cmyk-wrong-icc.tif', /ICC profile is malformed or incompatible/i],
  ['gray-invalid-icc.tif', /ICC profile is malformed or incompatible/i],
  ['image-depth.tif', /depth/i],
  ['tile-depth.tif', /depth/i],
  ['hostile-geometry.tif', /pixel/i],
  ['bigtiff.tif', /BigTIFF/i],
  ['malformed.tif', /malformed/i],
] as const)('refuses %s before codec acquisition', async (file, diagnostic) => {
  let loads = 0
  const port = createBrowserImageConversionPort({ loadWasm: async () => { loads++; return new Uint8Array() } })
  await expect(port.convert(input(readFileSync(new URL('../fixtures/images/' + file, import.meta.url))), signal())).rejects.toThrow(diagnostic)
  expect(loads).toBe(0)
  await port.dispose()
})

test('keeps charges for a cancelled load until the loader settles and then retries', async () => {
  let resolveLoad!: (bytes: Uint8Array) => void
  let markStarted!: () => void
  const started = new Promise<void>(resolve => { markStarted = resolve })
  let loads = 0
  const port = createBrowserImageConversionPort({
    loadWasm: () => {
      if (++loads > 1) return Promise.resolve(new Uint8Array(1))
      return new Promise(resolve => { resolveLoad = resolve; markStarted() })
    },
  })
  const accounting = createRuntimeBudget(512 * 1024 * 1024)
  const context = { accounting, retain() { throw new Error('Unexpected PNG') } }
  const controller = new AbortController()
  const pending = port.convert(input(), controller.signal, context)
  await started
  const owned = accounting.ownedBytes
  expect(owned).toBeGreaterThanOrEqual(15_488_888 + gray.length)
  await expect(port.convert(input(), signal())).rejects.toThrow(/active/i)
  controller.abort()
  await expect(pending).rejects.toMatchObject({ name: 'AbortError' })
  expect(accounting.ownedBytes).toBe(owned)
  resolveLoad(new Uint8Array(1))
  await expect.poll(() => accounting.ownedBytes).toBe(0)
  await expect(port.convert(input(), signal(), context)).rejects.toThrow(/length/i)
  expect(loads).toBe(2)
  expect(accounting.ownedBytes).toBe(0)
  await port.dispose()
})

test.each([
  { maxInputBytes: 0 },
  { maxOutputBytes: 64 * 1024 * 1024 + 1 },
  { maxPixels: Number.MAX_SAFE_INTEGER + 1 },
  { maxProfileBytes: 0.5 },
  { maxHeapBytes: 16 * 1024 * 1024 - 1 },
  { maxHeapBytes: 16 * 1024 * 1024 + 1 },
  { timeoutMs: 2 ** 31 },
])('validates transport and heap limits %o', limits => {
  expect(() => createBrowserImageConversionPort({ loadWasm: async () => new Uint8Array(), limits })).toThrow(/limit|cap/i)
})

test.each([
  ['gray.tif', { maxInputBytes: 32 }, /input limit/i],
  ['gray.tif', { maxPixels: 5 }, /pixel limit/i],
  ['gray-oriented-icc.tif', { maxProfileBytes: 32 }, /profile limit/i],
] as const)('refuses %s against a tighter policy before acquiring an asset', async (file, limits, message) => {
  let loads = 0
  const port = createBrowserImageConversionPort({ loadWasm: async () => { loads++; return new Uint8Array() }, limits })
  const bytes = readFileSync(new URL('../fixtures/images/' + file, import.meta.url))
  await expect(port.convert(input(bytes), signal())).rejects.toThrow(message)
  expect(loads).toBe(0)
  await port.dispose()
})

test('dispose cancels the caller and joins the outstanding loader before releasing ownership', async () => {
  let settle!: (bytes: Uint8Array) => void
  let ready!: () => void
  let suppliedSignal: AbortSignal | undefined
  const started = new Promise<void>(resolve => { ready = resolve })
  const port = createBrowserImageConversionPort({
    loadWasm: observed => new Promise(resolve => {
      suppliedSignal = observed
      settle = resolve
      ready()
    }),
  })
  const accounting = createRuntimeBudget(512 * 1024 * 1024)
  const pending = port.convert(input(), signal(), { accounting, retain() { throw new Error('Unexpected output') } })
  await started
  const closing = port.dispose()
  await expect(pending).rejects.toMatchObject({ name: 'AbortError' })
  await expect(port.convert(input(), signal())).rejects.toThrow(/disposed/i)
  expect(suppliedSignal?.aborted).toBe(true)
  expect(accounting.ownedBytes).toBeGreaterThan(0)
  settle(new Uint8Array())
  await closing
  expect(accounting.ownedBytes).toBe(0)
})

test('joins disposal when caller input access throws during admission', async () => {
  let closing: Promise<void> | undefined
  let loads = 0
  const port = createBrowserImageConversionPort({ loadWasm: async () => { loads++; return new Uint8Array() } })
  const request = {
    ...input(),
    get bytes(): Uint8Array {
      closing = port.dispose()
      throw new Error('Input getter failed after disposal')
    },
  }
  await expect(port.convert(request, signal())).rejects.toMatchObject({ name: 'AbortError' })
  await closing
  expect(loads).toBe(0)
  await expect(port.convert(input(), signal())).rejects.toThrow(/disposed/i)
})
