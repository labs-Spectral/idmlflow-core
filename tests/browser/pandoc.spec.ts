import { expect, test } from '@playwright/test'
import { ZipReader, Uint8ArrayReader, Uint8ArrayWriter } from '@zip.js/zip.js'
import type { PandocAstBudget, PandocAstPort, PandocDocument } from '../../src/pandoc/port.js'
declare global {
  interface Window { createPort(corrupt?: boolean): Promise<PandocAstPort>; budget: PandocAstBudget }
}
const ast: PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [
  { t: 'Header', c: [1, ['explicit-id', [], []], [{ t: 'Str', c: 'Heading' }]] },
  { t: 'Para', c: [{ t: 'Str', c: 'a\u00adb\u202fc---d' }, { t: 'Space' },
    { t: 'Image', c: [['', [], []], [], ['asset:opaque-id', '']] }] },
] }
test.beforeEach(async ({ page }) => { await page.goto('/tests/browser/fixture.html') })

test('keeps_idml_typography_unchanged', async ({ page }) => {
  const markdown = await page.evaluate(async ast => {
    const port = await window.createPort()
    try {
      const { bytes, runtimeVersion, mimeType } = await port.exportAst(ast, 'markdown', { budget: window.budget })
      return { text: new TextDecoder().decode(bytes), runtimeVersion, mimeType }
    } finally { await port.dispose() }
  }, ast)
  expect(markdown.runtimeVersion).toBe('3.9')
  for (const literal of ['#explicit-id', 'a\u00adb\u202fc---d', 'asset:opaque-id']) expect(markdown.text).toContain(literal)
})
test('math_fallback_is_not_success', async ({ page }) => {
  const results = await page.evaluate(async () => {
    const port = await window.createPort()
    async function convert(mathml: string, mode: 'inline' | 'display' = 'inline') {
      const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(mathml))
      return port.convertMathMl({ sourceId: 'formula', mode, mathml, mathmlSha256: Array.from(new Uint8Array(digest), b => b.toString(16).padStart(2, '0')).join('') })
    }
    try { return await Promise.all([
      convert('<math xmlns="http://www.w3.org/1998/Math/MathML"><mfrac><mi>x</mi><mn>2</mn></mfrac></math>'),
      convert('<math><unsupported>fallback</unsupported></math>'),
      convert('<math display="block"><mi>x</mi></math>'),
      convert('<math><mi>x</mi></math><math><mi>y</mi></math>'),
      convert('<math display="block"><msup><mi>x</mi><mn>2</mn></msup></math>', 'display'),
      convert('<?xml version="1.0"?><!--IDML formula--> <math><mi>x</mi></math> <!--end-->'),
      convert('unexpected <math><mi>x</mi></math>'),
    ]) } finally { await port.dispose() }
  })
  expect(results[0]).toMatchObject({ status: 'converted', converter: 'pandoc', runtimeVersion: '3.9', tex: '\\frac{x}{2}' })
  for (const result of results.slice(1, 4)) expect(result.status).toBe('unsupported')
  expect(results[4]).toMatchObject({ status: 'converted', tex: 'x^{2}' })
  expect(results[5]).toMatchObject({ status: 'converted', tex: 'x' })
  expect(results[6]).toMatchObject({ status: 'unsupported', diagnostic: expect.any(String) })
  const error = await page.evaluate(async () => {
    const host = window.budget
    window.budget = { ...host, maxOutputBytes: 10 }
    const port = await window.createPort()
    window.budget = host
    try {
      return await port.convertMathMl({ sourceId: 'Story/Eq1', mode: 'inline', mathmlSha256: '6d0e4901cc5b099344d89942c8774311b8a558879aaed74112343b3c63dbd0f1', mathml: '<math><mi>x</mi></math>' })
        .then(() => 'returned', e => e.diagnostic)
    } finally { await port.dispose() }
  })
  expect(error).toMatchObject({ code: 'limit_exceeded', phase: 'pandoc.math', severity: 'error', part: 'Story/Eq1' })
})
test('abort_terminates_pandoc_worker', async ({ page }) => {
  // Observe entry into the verified reactor itself. The forwarded function is the
  // actual synchronous WASM export, including on the operation being interrupted.
  await page.context().route('**/*pandoc.worker.js*', async route => {
    const response = await route.fetch()
    const observe = `
      const instantiatePandoc = WebAssembly.instantiate.bind(WebAssembly);
      WebAssembly.instantiate = async (...args) => {
        const loaded = await instantiatePandoc(...args);
        const wasm = loaded.instance.exports;
        return { ...loaded, instance: { exports: { ...wasm, convert(...params) {
          self.postMessage({ testEvent: 'entered-pandoc-convert' });
          return wasm.convert(...params);
        } } } };
      };
    `
    await route.fulfill({ response, body: observe + await response.text() })
  })
  const evidence = await page.evaluate(async ast => {
    const workers: Worker[] = []
    const terminated: Worker[] = []
    const NativeWorker = window.Worker
    let onWasmEntry: (() => void) | undefined
    window.Worker = class extends NativeWorker {
      constructor(url: URL | string, options?: WorkerOptions) {
        super(url, options)
        workers.push(this)
        this.addEventListener('message', event => {
          if (event.data?.testEvent === 'entered-pandoc-convert') onWasmEntry?.()
        })
      }
      override terminate() { terminated.push(this); super.terminate() }
    }
    const first = await window.createPort(), second = await window.createPort()
    const budget = window.budget
    try {
      await first.exportAst(ast, 'markdown', { budget })
      await second.exportAst(ast, 'markdown', { budget })
      const controller = new AbortController()
      onWasmEntry = () => { onWasmEntry = undefined; setTimeout(() => controller.abort(), 5) }
      const slow = { ...ast, blocks: Array.from({ length: 30_000 }, () => ast.blocks[0]) }
      const outcome = await first.exportAst(slow, 'docx', { budget, signal: controller.signal }).then(() => 'returned', e => ({ name: e.name, code: e.diagnostic.code }))
      const owned = terminated.length === 1 && terminated[0] === workers[0]
      const after = await Promise.all([first, second].map(p => p.exportAst(ast, 'markdown', { budget })))
      return { outcome, owned, entered: onWasmEntry === undefined, workers: workers.length, after: after.map(r => new TextDecoder().decode(r.bytes)) }
    } finally { await Promise.all([first.dispose(), second.dispose()]); window.Worker = NativeWorker }
  }, ast)
  expect(evidence).toMatchObject({ outcome: { name: 'AbortError', code: 'cancelled' }, owned: true, entered: true, workers: 3 })
  expect(evidence.after[0]).toContain('#explicit-id')
  expect(evidence.after[1]).toBe(evidence.after[0])
})

test('exports Office and EPUB packages and consumes an explicit Unicode reference document', async ({ page }) => {
  const evidence = await page.evaluate(async () => {
    const port = await window.createPort()
    const ast: PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks: [
      { t: 'Div', c: [['', [], [['custom-style', 'Editorial Style']]], [{ t: 'Para', c: [{ t: 'Str', c: 'Editorial' }] }]] },
    ] }
    const budget = window.budget
    try {
      const ref = await port.exportAst(ast, 'docx', { budget })
      const other = await Promise.all([
        port.exportAst(ast, 'docx', { budget, referenceDoc: { filename: 'référence.docx', bytes: ref.bytes } }),
        port.exportAst(ast, 'odt', { budget }), port.exportAst(ast, 'epub', { budget }),
      ])
      const invalid = await port.exportAst(ast, 'docx', { budget, referenceDoc: { filename: 'invalid.docx', bytes: new Uint8Array([1, 2]) } })
        .then(() => 'returned', e => e.diagnostic)
      const limited = await port.exportAst(ast, 'docx', { budget: { ...budget, maxOutputBytes: 10 }, referenceDoc: { filename: 'good.docx', bytes: ref.bytes } })
        .then(() => 'returned', e => e.diagnostic)
      return { packages: other.map(r => [r.mimeType, ...r.bytes.subarray(0, 4)]), invalid, limited }
    } finally { await port.dispose() }
  })
  expect(evidence.packages).toEqual([
    ['application/vnd.openxmlformats-officedocument.wordprocessingml.document', 80, 75, 3, 4],
    ['application/vnd.oasis.opendocument.text', 80, 75, 3, 4], ['application/epub+zip', 80, 75, 3, 4],
  ])
  expect(evidence.invalid).toMatchObject({ code: 'conversion_failed', phase: 'pandoc.export', part: 'invalid.docx', severity: 'error' })
  expect(evidence.limited).toMatchObject({ code: 'limit_exceeded', phase: 'pandoc.export', severity: 'error', part: 'output.docx' })
})

test('verifies the loaded WASM digest before executing', async ({ page }) => {
  const message = await page.evaluate(async ast => {
    const port = await window.createPort(true)
    try { return await port.exportAst(ast, 'markdown', { budget: window.budget }).then(() => 'returned', e => e.diagnostic) }
    finally { await port.dispose() }
  }, ast)
  expect(message).toMatchObject({ code: 'asset_integrity', phase: 'pandoc.load', severity: 'error', part: 'pandoc.wasm' })
})

test('embeds explicit raw EPUB media and stylesheet bytes', async ({ page }) => {
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=', 'base64')
  const css = 'body { color: #317e60 }'
  const data = await page.evaluate(async ({ image, css }) => {
    const port = await window.createPort()
    try {
      const ast: PandocDocument = { 'pandoc-api-version': [1, 23, 1, 1], meta: {
          css: { t: 'MetaList', c: [{ t: 'MetaInlines', c: [{ t: 'Code', c: [['', [], []], 'custom.css'] }] }] },
          stylesheet: { t: 'MetaString', c: 'unused.css' }, 'cover-image': { t: 'MetaString', c: 'pixel.png' },
        },
        blocks: [{ t: 'RawBlock', c: ['html', '<img alt="pixel" src="pixel.png">'] }] }
      const files = { 'pixel.png': Uint8Array.from(image), 'custom.css': new TextEncoder().encode(css) }
      const result = await port.exportAst(ast, 'epub', { files, budget: window.budget })
      const missing = await port.exportAst(ast, 'epub', { files: { 'pixel.png': files['pixel.png'] }, budget: window.budget })
        .then(() => 'returned', e => e.diagnostic)
      return { bytes: Array.from(result.bytes), stderr: result.stderr, missing }
    } finally { await port.dispose() }
  }, { image: Array.from(png), css })
  expect(data.missing).toMatchObject({ code: 'resource_missing', phase: 'pandoc.resources', part: 'custom.css', severity: 'error' })
  expect(data.stderr).toBe('') // Successful resource loads are logged separately by Pandoc.
  const zip = new ZipReader(new Uint8ArrayReader(Uint8Array.from(data.bytes)), { useWebWorkers: false })
  try {
    const entries = await zip.getEntries()
    for (const [extension, bytes] of [['.png', png], ['.css', Buffer.from(css)]] as const) {
      const entry = entries.find(entry => entry.filename.endsWith(extension))
      if (!entry || entry.directory) throw new Error('Missing packaged EPUB ' + extension)
      expect(Buffer.from(await entry.getData(new Uint8ArrayWriter()))).toEqual(bytes)
    }
  } finally { await zip.close() }
})

test('shared caller abort releases active and queued work before a new conversion', async ({page}) => {
  const result = await page.evaluate(async () => {
    const {createPandocAstPort} = await import('/dist/pandoc/port.js' as string)
    const caller = new AbortController()
    caller.signal.addEventListener('abort', e => e.stopImmediatePropagation())
    let owned: AbortSignal | undefined
    const port = createPandocAstPort({budget:window.budget, loadPandocWasm: async (signal: AbortSignal) => {
      if (!owned) { owned = signal; return new Promise(() => {}) }
      return new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', {signal})).arrayBuffer())
    }})
    const ast = {'pandoc-api-version':[1,23,1,1],meta:{},blocks:[{t:'Para',c:[{t:'Str',c:'Ready'}]}]}
    const write = (signal?: AbortSignal) => port.exportAst(ast,'markdown',{budget:window.budget,signal})
    try {
      const jobs = [write(caller.signal),write(caller.signal)].map(p => p.catch((e: Error) => e.name))
      caller.abort()
      if (!owned?.aborted) throw Error('Supplier still owns the cancelled job')
      const cancelled = await Promise.all(jobs)
      const bad = await port.convertMathMl({sourceId:'eq1',mode:'inline',mathml:'<math><mi>x</mi></math>',mathmlSha256:'0'.repeat(64)})
        .then(() => null, (e: {diagnostic:unknown}) => e.diagnostic)
      return {cancelled, bad, text:new TextDecoder().decode((await write()).bytes)}
    } finally { await port.dispose() }
  })
  expect(result).toMatchObject({cancelled:['AbortError','AbortError'],bad:{code:'asset_integrity',part:'eq1'},text:'Ready\n'})
})
