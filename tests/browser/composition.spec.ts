import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { expect, test } from '@playwright/test'
import { budget, composedBook, limits, mapping } from '../fixtures/projection-book.js'
import type { CompositionRequest } from '../../src/index.js'

const sha = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex')
const hostPolicy = { idmlHeapBytes: 64 * 2 ** 20, pandocHeapBytes: 192 * 2 ** 20, maxSharedBytes: 1536 * 2 ** 20 }
const regions = ['East', 'West', 'North', 'South', 'Coast', 'Harbour', 'Hill', 'Valley', 'Lake', 'Cape', 'Port', 'Bay']
for (const scenario of ['chapter', 'shared', 'illustrated'] as const) {
  test('composed writers ' + scenario, async ({ page, browser }, info) => {
    const book = composedBook(scenario === 'illustrated' ? regions : regions.slice(0, 2))
    const references = Object.fromEntries(['docx', 'odt'].map(format =>
      [format, [...execFileSync('python3', ['tests/fixtures/writers/reference.py', format])]]))
    if (scenario === 'illustrated') {
      for (const [worker, probe] of [['idml', 'runtime'], ['pandoc', 'runtime'], ['images', 'image']] as const) {
        const script = await readFile('tests/browser/' + probe + '-probe' + (probe === 'image' ? '.worker' : '') + '.js', 'utf8')
        await page.context().route('**/' + worker + '.worker.js*', async route => {
          const response = await route.fetch()
          await route.fulfill({ response, body: '{\n' + script + '\n}\n' + await response.text() })
        })
      }
    }
    await page.goto('/tests/browser/fixture.html')
    await page.waitForFunction(() => !!window.projectionSdk)
    const results = await page.evaluate(async ({ book, scenario, limits, budget, mapping, hostPolicy, references }) => {
      const sdk = window.projectionSdk
      const load = async (path: string, signal?: AbortSignal) => new Uint8Array(await (await fetch(path, { signal })).arrayBuffer())
      const runtime = sdk.createBrowserRuntime({ hostPolicy, limits, budget,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
        loadPandocWasm: signal => load('/assets/pandoc/pandoc.wasm', signal),
        loadImageMagickWasm: signal => load('/assets/images/magick.wasm', signal) })
      const heaps: Record<string, number> = {}
      let workersStarted = 0, workersRetired = 0
      const Native = window.Worker
      window.Worker = class extends Native {
        constructor(url: URL | string, options?: WorkerOptions) {
          super(url, options)
          workersStarted++
          this.addEventListener('message', ({ data }) => {
            const sample = data.qualification
            if (sample?.heapBytes) heaps[sample.owner] = Math.max(heaps[sample.owner] ?? 0, sample.heapBytes)
            if (data.measuredHeap) heaps.images = Math.max(heaps.images ?? 0, data.measuredHeap)
          })
        }
        override terminate() { workersRetired++; super.terminate() }
      }
      const baseline = runtime.ownedBytes
      const files = book.map(ch => ch.files.map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) })))
      const sequence = scenario === 'illustrated' ? book.map((_, i) => i) : scenario === 'chapter' ? [1, 0, 1] : [0, 1]
      const order = { source: scenario === 'shared' ? 'manual' : 'plugin', modifiedByUser: scenario === 'shared' }
      const outputs = []
      let singleChapter
      try {
        const occurrences = sequence.map((i, p) => ({
          id: book[i].region + '-' + p, mapping, scope: scenario === 'shared' ? 'shared' as const : 'chapter' as const,
          source: { files: scenario === 'shared' ? files.flat() : files[i], document: { relativePath: files[i][0].relativePath } },
          provenance: { region: book[i].region },
        }))
        const formats = scenario === 'illustrated' ? ['docx'] as const : ['docx', 'odt', 'markdown'] as const
        for (const format of formats) {
          const request: CompositionRequest = { occurrences, order, referencePolicy: 'keep-text',
            ...(format !== 'markdown' && scenario !== 'shared' && { metadata: { title: 'Tidal surveys', lang: 'en-GB' } }),
            target: { format, ...(format === 'docx' && { wordStyleNames: [
              { family: 'paragraph', roles: ['epigraph'], name: 'Opening Quotation', referenceStyleId: 'IDML-P-epigraph' },
              { family: 'character', roles: ['term'], name: 'Survey Term', referenceStyleId: 'IDML-C-term' },
            ] }), ...(format === 'markdown' ? { markdownMediaDirectory: 'media' } :
              { referenceDoc: { filename: 'survey.' + format, bytes: Uint8Array.from(references[format]) } }) } }
          const t0 = performance.now()
          const ready = await runtime.checkComposition(request)
          if (!ready.exportable) throw Error(JSON.stringify(ready.issues.filter(i => i.kind === 'blocker')))
          const t1 = performance.now()
          let artifact
          try { artifact = await runtime.compose(request, { expectedBinding: ready.binding }) }
          catch (error) { throw Error(JSON.stringify((error as { issues: unknown[] }).issues?.slice(-2))) }
          outputs.push({ format, order, sequence, bytes: [...artifact.bytes], receipt: artifact.receipt,
            files: Object.fromEntries(Object.entries(artifact.files).map(([k, v]) => [k, [...v]])),
            binding: ready.binding, checkMs: t1 - t0, composeMs: performance.now() - t1,
            cost: ready.cost, peak: runtime.peakBytes, idle: runtime.ownedBytes })
        }
        if (scenario === 'chapter') {
          const target = {format: 'markdown', markdownMediaDirectory: 'media'} as const
          const mono = await runtime.convert(files[0], mapping, {format:'markdown'},
            {markdownMediaDirectory:'media', referencePolicy:'keep-text'})
          const composed = await runtime.compose({occurrences:[occurrences[1]], order, target, referencePolicy:'keep-text'})
          const content = async (artifact: typeof mono | typeof composed) => ({
            markdown: new TextDecoder().decode(artifact.bytes),
            hashes: Object.fromEntries(await Promise.all(Object.entries(artifact.files).map(async ([path, bytes]) => [
              path, Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)), b => b.toString(16).padStart(2,'0')).join(''),
            ]))),
          })
          singleChapter = [await content(mono), await content(composed)]
        }
      } finally { await runtime.dispose(); window.Worker = Native }
      return { outputs, singleChapter, baseline, final: runtime.ownedBytes, heaps, workersStarted, workersRetired }
    }, { book, scenario,
      limits: scenario === 'illustrated' ? { ...limits, maxMediaCacheBytes: 1_000_000, maxPartBytes: 200_000 } : limits,
      budget: scenario === 'illustrated' ? { ...budget, maxFiles: 32 } : budget, mapping, hostPolicy, references })
    if (results.singleChapter) {
      const normalize = (output: { markdown: string; hashes: Record<string, string> }) => {
        // Marker spellings and media paths carry source-specific identities. Normalize by
        // first occurrence and actual bytes, keeping all text, link uses and writer markup.
        const ids = new Map<string, number>()
        return output.markdown.replace(/([({])#([^} )]+)/g, (_full, open: string, id: string) => {
          if (!ids.has(id)) ids.set(id, ids.size + 1)
          return open + '#anchor' + ids.get(id)
        }).replace(/!\[([^\]]*)\]\(([^)]+)\)/g, (_full, alt: string, href: string) => {
          const hash = output.hashes[decodeURIComponent(href)]
          expect(hash).toMatch(/^[a-f0-9]{64}$/)
          return '![' + alt + '](' + hash + ')'
        })
      }
      expect(normalize(results.singleChapter[1])).toBe(normalize(results.singleChapter[0]))
    }
    expect(results.final).toBe(0)
    expect(results.workersRetired).toBe(results.workersStarted)
    if (scenario === 'illustrated') expect(Object.keys(results.heaps).sort()).toEqual(['idml', 'images', 'pandoc'])
    await mkdir(info.outputDir, { recursive: true })
    for (const out of results.outputs) {
      const { bytes, files, receipt, ...metrics } = out
      await writeFile(info.outputPath('book.' + out.format), Uint8Array.from(bytes))
      await writeFile(info.outputPath(out.format + '.json'), JSON.stringify({ ...metrics, receipt,
        hostPolicy, heaps: results.heaps, workersStarted: results.workersStarted, workersRetired: results.workersRetired, browser: browser.version(), baseline: results.baseline, final: results.final }, null, 2))
      expect(receipt.binding).toBe(out.binding)
      if (out.format !== 'markdown') expect(receipt.options.reference?.sha256).toBe(sha(Uint8Array.from(references[out.format])))
      expect(receipt.artifact).toEqual({ sha256: sha(Uint8Array.from(bytes)), byteLength: bytes.length })
      expect(receipt.order).toEqual(out.order)
      expect(receipt.occurrences.map(ch => ch.id)).toEqual(out.sequence.map((i, p) => book[i].region + '-' + p))
      const ordered = out.sequence.map(i => book[i])
      const regions = ordered.map(ch => ch.region)
      const facts = JSON.parse(execFileSync('python3', ['tests/fixtures/writers/inspect_composition.py', out.format,
        JSON.stringify(regions), receipt.metadata.title ?? ''], { input: Uint8Array.from(bytes), encoding: 'utf8' })) as {
        body: (string | [string, string])[]; notes: (string | [string, string])[][]
      }
      const physical = (use: string | [string, string]) => {
        if (typeof use !== 'string') return use
        const path = decodeURIComponent(use)
        expect(path).toMatch(/^media\/r-[0-9a-f]{64}\.(png|jpg)$/)
        return [path, sha(Uint8Array.from(files[path]))]
      }
      const bodyUses = facts.body.map(physical)
      const assetHashes = new Set<string>()
      ordered.forEach((ch, i) => {
        const occurrence = receipt.occurrences[i]
        expect(occurrence).toMatchObject({ position: i, source: { relativePath: ch.files[0].name,
          byteLength: ch.files[0].bytes.length, sha256: sha(Uint8Array.from(ch.files[0].bytes)) },
          scope: scenario === 'shared' ? 'shared' : 'chapter', callerProvenance: { region: ch.region } })
        const image = (suffix: string) => sha(Uint8Array.from(ch.files.find(f => f.name.endsWith(suffix))!.bytes))
        const expected = [image('/photo.png'), image('/photo.png'),
          '875cdaa72b55b2b509fb287e0e4de3908b9694f7f6d45b1e79b82ae1e25a0c30',
          ch.region === 'East' ? image('/absent.png') : null, image('.jpg')]
        expect(occurrence.media.map(m => m.sha256)).toEqual(expected)
        expect(occurrence.media[2].derivation?.sourceSha256).toBe(image('.tif'))
        expect(facts.notes[i]).toHaveLength(1)
        for (const [j, m] of occurrence.media.entries()) {
          if (expected[j] === null) {
            expect(m).toMatchObject({ placeholder: expect.any(String), filename: null, assetKey: null })
            continue
          }
          const [location, hash] = j === 4 ? physical(facts.notes[i][0]) : bodyUses.shift()!
          expect(hash).toBe(expected[j])
          expect(receipt.assets[m.assetKey!].locations).toContain(location)
          const read = occurrence.reads.find(read => read.resourceId === m.origin?.id)
          expect(read?.relativePath).toMatch(new RegExp('^' + ch.region + '/Links/'))
          assetHashes.add(hash)
        }
      })
      expect(bodyUses).toHaveLength(0)
      expect(Object.keys(files)).toHaveLength(out.format === 'markdown' ? assetHashes.size : 0)
      for (const [path, data] of Object.entries(files)) {
        expect(receipt.files[path]).toEqual({ sha256: sha(Uint8Array.from(data)), byteLength: data.length })
      }
    }
  })
}

test('composed cancellation retires an active writer and a single chapter matches the mono fragment', async ({ page }) => {
  await page.context().route('**/pandoc.worker.js*', async route => {
    const response = await route.fetch()
    const probe = `
      const instantiate = WebAssembly.instantiate.bind(WebAssembly);
      WebAssembly.instantiate = async (...args) => {
        const loaded = await instantiate(...args);
        const wasm = loaded.instance.exports;
        return {...loaded, instance:{exports:{...wasm, convert(...params) {
          self.postMessage({composedWriterEntry:true}); return wasm.convert(...params);
        }}}};
      };
    `
    await route.fulfill({ response, body: probe + await response.text() })
  })
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => !!window.projectionSdk)
  const book = [...execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '0'])]
  const evidence = await page.evaluate(async ({ book, hostPolicy, budget, limits }) => {
    const sdk = window.projectionSdk
    let active: AbortController | undefined
    const Native = window.Worker
    let retired = 0, entered = 0
    window.Worker = class extends Native {
      constructor(url: string | URL, options?: WorkerOptions) {
        super(url, options)
        this.addEventListener('message', ({data}) => { if (data.composedWriterEntry && active) {
          entered++; active.abort(Error('cancel active writer')); active = undefined
        } })
      }
      override terminate() { retired++; super.terminate() }
    }
    const runtime = sdk.createBrowserRuntime({ hostPolicy, budget, limits, wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
      loadPandocWasm: async signal => new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', {signal})).arrayBuffer()) })
    const files = [{ relativePath: 'Survey.idml', file: new Blob([Uint8Array.from(book)]) }]
    const mapping = { rules: [{ source: { category: 'paragraph' as const, name: 'Body' }, target: {kind:'Para' as const} }] }
    const request: CompositionRequest = { occurrences: [{id:'one',source:{files},mapping}], order: {source:'manual',modifiedByUser:false},
      referencePolicy:'keep-text', target:{format:'markdown',markdownMediaDirectory:'media'} }
    try {
      const mono = await runtime.convert(files, mapping, {format:'markdown'}, { markdownMediaDirectory:'media' })
      const baseline = runtime.ownedBytes
      const rejected = async (signal: AbortSignal) => runtime.compose(request, {signal}).then(() => 'published', e => e.message)
      const before = await rejected(AbortSignal.abort(Error('cancel before writer')))
      active = new AbortController()
      const during = await rejected(active.signal)
      const afterAbort = runtime.ownedBytes
      const cancelledWorkers = retired
      const out = await runtime.compose(request)
      return { before, during, entered, cancelledWorkers, baseline, afterAbort, idle:runtime.ownedBytes,
        mono:[...mono.bytes], composed:[...out.bytes], files:Object.keys(out.files) }
    } finally { await runtime.dispose(); window.Worker = Native }
  }, { book, budget, limits, hostPolicy })
  expect(evidence).toMatchObject({ before:'cancel before writer', during:'cancel active writer',
    entered:1, cancelledWorkers:1, files:[], composed:evidence.mono, afterAbort:evidence.baseline, idle:evidence.baseline })
})
