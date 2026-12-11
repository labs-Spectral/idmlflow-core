import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFile, writeFile } from 'node:fs/promises'
import { expect, test } from '@playwright/test'
import { bookFiles, budget, limits, mapping } from '../fixtures/projection-book.js'
import profiles from '../../src/runtime-calibration.json' with { type: 'json' }

const csp = "default-src 'none'; base-uri 'none'; form-action 'none'; object-src 'none'; connect-src 'self' blob: ipc: http://ipc.localhost; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; worker-src 'self'"
const sha = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex')
test('local image runtime verifies derived writer media, lazy ownership and cancellation', async ({ page, context, browser }, info) => {
  const headers = { 'Content-Security-Policy': csp }
  await context.route('**/image-host.html', route => route.fulfill({ headers, contentType: 'text/html',
    body: '<!doctype html><title>Local image runtime</title><script type="module" src="/image-host.js"></script>' }))
  await context.route('**/image-host.js', route => route.fulfill({ headers, contentType: 'text/javascript',
    body: "import * as sdk from '/dist/index.js'; window.projectionSdk = sdk" }))
  await context.route('**/*.worker.js*', async route => {
    const response = await route.fetch()
    await route.fulfill({ response, headers: { ...response.headers(), ...headers } })
  })
  const [probe, workerSource] = await Promise.all(['tests/browser/image-probe.worker.js', 'dist/images/images.worker.js']
    .map(path => readFile(path, 'utf8')))
  await context.route('**/image-probe.worker.js', route => route.fulfill({ headers, contentType: 'text/javascript',
    body: '{\n' + probe + '\n}\n' + workerSource }))
  const book = bookFiles()
  const plate = await readFile('tests/fixtures/images/rgb.tif')
  const small = [...execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '2'])]
  const inputs = book.map(f => ({ ...f, bytes: f.name.endsWith('.tif') ? [...plate] : f.bytes }))
  const reference = [...execFileSync('python3', ['tests/fixtures/writers/reference.py', 'odt'])]
  const violations: string[] = []
  const external = new Set<string>()
  context.on('request', request => {
    if (new URL(request.url()).origin !== 'http://127.0.0.1:4179') external.add(request.url())
  })
  page.on('console', msg => { if (msg.type() === 'error') violations.push(msg.text()) })
  await page.goto('/image-host.html')
  await page.waitForFunction(() => !!window.projectionSdk)
  const result = await page.evaluate(async ({ inputs, mapping, budget, limits, profile, reference, small }) => {
    const sdk = window.projectionSdk
    const worker = globalThis.Worker
    const heaps: number[] = []
    const lifecycle = { started: 0, retired: 0 }
    globalThis.Worker = class extends worker {
      private image: boolean
      constructor(url: URL | string, options?: WorkerOptions) {
        const image = String(url).includes('images.worker')
        super(image ? '/tests/browser/image-probe.worker.js' : url, options)
        this.image = image
        if (image) {
          lifecycle.started++
          this.addEventListener('message', ({data}) => { if (data.ok) heaps.push(data.measuredHeap) })
        }
      }
      override terminate() { if (this.image) lifecycle.retired++; return super.terminate() }
    }
    const local = async (url: string, signal?: AbortSignal) => new Uint8Array(await (await fetch(url, { signal })).arrayBuffer())
    let loads = 0, fail = false, block: (() => void) | undefined
    const create = (maxSharedBytes?: number) => {
      const config: Parameters<typeof sdk.createQualifiedBrowserRuntime>[0] = {
        profile, budget, limits, maxSharedBytes, wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
        loadPandocWasm: signal => local('/assets/pandoc/pandoc.wasm', signal),
        loadImageMagickWasm: async signal => {
          loads++
          if (fail) throw Error('required local asset unavailable')
          if (block) {
            block()
            await new Promise<void>((_, reject) => signal.addEventListener('abort', () => reject(signal.reason), { once: true }))
          }
          return local('/assets/images/magick.wasm', signal)
        },
      }
      return sdk.createQualifiedBrowserRuntime(Object.create(config))
    }
    const files = inputs.map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) }))
    const compatible = [{ relativePath: 'small.idml', file: new Blob([Uint8Array.from(small)]) }]
    const mediaDirectory = { markdownMediaDirectory: 'media' as const }
    const runtime = create()
    const base = runtime.ownedBytes
    const readback = []
    let phase = 'laziness'
    let idleLoads, failedOwned, warm, abortError, rejected, reused
    try {
      await runtime.convert(files.filter(f => !f.relativePath.endsWith('.tif')), mapping, { format: 'markdown' })
      await runtime.convert(compatible, mapping, { format: 'markdown' })
      await runtime.convert(files, { ...mapping, rules: mapping.rules!.map(rule => rule.source.name === 'Body' ? { ...rule, target: { kind: 'Delete' } } : rule) }, { format: 'markdown' })
      idleLoads = loads
      phase = 'required loader'
      fail = true
      try { await runtime.convert(files, mapping, { format: 'markdown' }); throw Error('expected loader failure') }
      catch (error) { if (!(error as Error).message.includes('required local asset unavailable')) throw error }
      failedOwned = runtime.ownedBytes
      fail = false
      phase = 'cancellation'
      const controller = new AbortController()
      let entered!: () => void
      const started = new Promise<void>(resolve => { entered = resolve })
      block = entered
      const job = runtime.convert(files, mapping, { format: 'markdown' }, { ...mediaDirectory, signal: controller.signal }).catch(e => e.name)
      await started
      controller.abort()
      abortError = await job
      block = undefined
      for (const format of ['markdown', 'odt', 'docx'] as const) {
        phase = format
        const referenceDoc = format === 'odt' ? { filename: 'house.odt', bytes: Uint8Array.from(reference) } : undefined
        const result = await runtime.convert(files, mapping, { format }, { ...mediaDirectory, referenceDoc })
        const plate = result.receipt.media.find(r => r.derivation)!
        readback.push({ format, bytes: result.bytes.length, artifact: result.receipt.artifact,
          derivation: plate.derivation, filename: plate.filename, locations: plate.locations, disposition: plate.disposition,
          files: Object.keys(result.files),
          sidecar: plate.filename && result.files[plate.filename] ? [...result.files[plate.filename]] : null })
      }
      warm = runtime.ownedBytes
    } catch (e) { throw new Error(phase + ': ' + ((e as Error).message ?? JSON.stringify(e))) } finally { await runtime.dispose() }
    const flatRuntime = create()
    let flatPeak
    try {
      const flat = await flatRuntime.convert(files, mapping, { format: 'markdown' })
      if (Object.keys(flat.files).some(path => path.includes('/'))) throw Error('Expected flat Markdown sidecars')
      flatPeak = flatRuntime.peakBytes
    } finally { await flatRuntime.dispose() }
    const peakRuntime = create()
    let peak
    try { await peakRuntime.convert(files, mapping, { format: 'markdown' }, mediaDirectory); peak = peakRuntime.peakBytes }
    finally { await peakRuntime.dispose() }
    globalThis.Worker = worker
    const exact = create(peak)
    let exactHash
    try { exactHash = (await exact.convert(files, mapping, { format: 'markdown' }, mediaDirectory)).receipt.artifact.sha256 }
    finally { await exact.dispose() }
    const short = create(peak - 1)
    try {
      try { await short.convert(files, mapping, { format: 'markdown' }, mediaDirectory) }
      catch (e) { rejected = (e as { diagnostic: { code: string } }).diagnostic.code }
      reused = (await short.convert(compatible, mapping, { format: 'markdown' })).receipt.artifact.sha256
    } finally { await short.dispose() }
    // Dispose while the loader owns an active job. Release joins its real cancellation.
    const closing = create()
    let started!: () => void
    const loader = new Promise<void>(resolve => { started = resolve })
    block = started
    const cancelled = closing.convert(files, mapping, { format: 'markdown' }, mediaDirectory).then(() => 'unexpected artifact', e => e.name)
    await loader
    await closing.dispose()
    const disposed = await cancelled
    return { idleLoads, loads, base, failedOwned, warm, flatPeak, peak, exactHash, exactFinal: exact.ownedBytes,
      disposed, disposedFinal: closing.ownedBytes, final: runtime.ownedBytes, peakFinal: peakRuntime.ownedBytes,
      shortFinal: short.ownedBytes, abortError, rejected, reused, heaps, lifecycle, readback }
  }, { inputs, small, budget, limits, mapping, profile: profiles.browser, reference })
  await writeFile(info.outputPath('images.json'), JSON.stringify({ browser: browser.version(), project: info.project.name,
    source: sha(plate), documentSha256: sha(Uint8Array.from(book[0].bytes)), mappingSha256: sha(Buffer.from(JSON.stringify(mapping))),
    csp, violations, external: [...external], ...result }, null, 2))
  expect(violations).toEqual([])
  expect([...external]).toEqual([])
  expect(result).toMatchObject({ idleLoads: 0, failedOwned: result.base, final: 0, shortFinal: 0, peakFinal: 0,
    abortError: 'AbortError', disposed: 'AbortError', disposedFinal: 0, exactFinal: 0, rejected: 'limit_exceeded' })
  expect(result.exactHash).toBe(result.readback[0].artifact.sha256)
  expect(result.reused).toMatch(/^[a-f0-9]{64}$/)
  expect(result.warm).toBeGreaterThan(result.base)
  expect(result.lifecycle.retired).toBe(result.lifecycle.started)
  expect(result.heaps.length).toBeGreaterThanOrEqual(4)
  expect(result.heaps.every(value => value >= 16 * 2 ** 20 && value <= 256 * 2 ** 20)).toBe(true)
  for (const read of result.readback) {
    expect(read.artifact.byteLength).toBe(read.bytes)
    expect(read.derivation?.sourceSha256).toBe(sha(plate))
    expect(read.derivation?.outputSha256).toBe('875cdaa72b55b2b509fb287e0e4de3908b9694f7f6d45b1e79b82ae1e25a0c30')
    if (read.format === 'markdown') {
      expect(read.disposition).toBe('linked')
      expect(read.filename).toMatch(/^media\/r-derivative\./)
      expect(read.locations).toEqual([read.filename])
      expect(sha(Uint8Array.from(read.sidecar!))).toBe(read.derivation?.outputSha256)
    } else {
      expect(read.disposition).toBe('embedded')
      expect(read.files).toEqual([])
      expect(read.locations.length).toBeGreaterThan(0)
    }
  }
})
