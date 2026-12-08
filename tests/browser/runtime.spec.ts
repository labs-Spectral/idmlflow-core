import { test, expect, type Page } from '@playwright/test'
import { writeFile } from 'node:fs/promises'
import { createHash } from 'node:crypto'
import { bookFiles, mapping as linkedMapping } from '../fixtures/projection-book.js'
import profiles from '../../src/runtime-calibration.json' with { type: 'json' }
const mapping = {
  name: 'Body',
  rules: [{ source: { category: 'paragraph' as const, name: 'Body' }, target: { kind: 'Para' as const } }],
}
const { engine: limits, pandoc: budget } = profiles.cli
import { execFileSync } from 'node:child_process'

type Sample = {
  kind: string
  at: number
  owner?: string
  heapBytes?: number
  workerId?: number
  generation?: number
  jobId?: number
}
declare global {
  interface Window {
    runtimeSamples: Sample[]
  }
}
async function observe(page: Page, fault = false, fixedWriterClock = false) {
  await page.addInitScript(({fault, fixedWriterClock}) => {
    window.runtimeSamples = []
    let generation = 0, nextWorkerId = 0
    const linearMemory = new Map<Worker, number>()
    const Native = window.Worker
    window.Worker = class extends Native {
      readonly probeId = ++nextWorkerId
      constructor(url: string | URL, options?: WorkerOptions) {
        const owner = String(url).includes('pandoc') ? 'pandoc' : 'idml'
        const inject = fault && owner === 'idml' && ++generation === 1
        const query = inject ? '?fault' : owner === 'pandoc' && fixedWriterClock ? '?writerEpochNs=' + fixedWriterClock : ''
        super('/tests/browser/' + owner + '-probe.worker.js' + query, options)
        const record = (kind: string, fields = {}) =>
          window.runtimeSamples.push({
            kind,
            owner, workerId: this.probeId,
            at: performance.timeOrigin + performance.now(),
            ...fields,
          })
        record('worker-start')
        this.addEventListener('message', ({ data }) => {
          if (data.allocationUse) record('writer-use', { jobId: data.id, ...data.allocationUse })
          if (data.responseUse) record('native-response-use', {
            jobId:data.jobId, requestId:data.requestId, generation:data.generation, ...data.responseUse,
          })
          if (data.qualification) {
            if (data.qualification.heapBytes) linearMemory.set(this, data.qualification.heapBytes)
            window.runtimeSamples.push(data.qualification)
          } else if (data.kind === 'resourceRead') {
            record('resource-read', { generation: data.generation, jobId: data.jobId })
          } else if (data.ok || data.kind === 'result')
            record('reply', {
              generation: data.generation,
              jobId: data.jobId,
              outputBytes: data.result?.bytes?.byteLength,
              serializedResultBytes: data.output
                ? new TextEncoder().encode(JSON.stringify(data.output)).length
                : undefined,
            })
        })
      }
      override postMessage(message: unknown, options: Transferable[] | StructuredSerializeOptions = []) {
        const transfer = Array.isArray(options) ? options : (options.transfer ?? [])
        const grant = message as { id?: number, allocationBytes?: number }
        if (grant.allocationBytes !== undefined) window.runtimeSamples.push({ kind: 'writer-offer', workerId: this.probeId, at: performance.timeOrigin + performance.now(), jobId: grant.id, ...{ bytes: grant.allocationBytes } })
        const native = message as {responseBytes?:number, jobId?:number, requestId?:number, generation?:number}
        if (native.responseBytes !== undefined) window.runtimeSamples.push({
          kind:'native-response-offer', at:performance.timeOrigin + performance.now(), workerId:this.probeId,
          jobId:native.jobId, generation:native.generation, ...{requestId:native.requestId, bytes:native.responseBytes},
        })
        const bytes = transfer.reduce<number>((n, b) => n + (b instanceof ArrayBuffer ? b.byteLength : 0), 0)
        super.postMessage(message, transfer)
        const run = message as { kind?: string, operation?: string, args?: [unknown, { bytes: unknown }], jobId?: number }
        if (run.kind === 'run' && run.operation === 'supplyResource') {
          const supplied = run.args?.[1]?.bytes
          window.runtimeSamples.push({
            kind: 'direct-supply', jobId: run.jobId, at: performance.timeOrigin + performance.now(),
            ...{ numberArrayBytes: Array.isArray(supplied) ? supplied.length : null, transfers: transfer.length },
          })
        }
        if (bytes)
          window.runtimeSamples.push({
            kind: 'transfer',
            at: performance.timeOrigin + performance.now(),
            ...{ bytes, detached: transfer.every((b) => !(b instanceof ArrayBuffer) || b.byteLength === 0) },
          })
      }
      override terminate() {
        const retiredHeapBytes = linearMemory.get(this) ?? 0
        linearMemory.delete(this)
        window.runtimeSamples.push({
          kind: 'worker-terminate', workerId: this.probeId,
          at: performance.timeOrigin + performance.now(),
          ...{ retiredHeapBytes, activeHeapBytes: [...linearMemory.values()].reduce((sum, n) => sum + n, 0) },
        })
        super.terminate()
      }
    }
  }, {fault, fixedWriterClock: fixedWriterClock ? fixtureClock.epochNs : undefined})
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => !!window.projectionSdk)
}

const fixtureClock = { scope: 'Pandoc WASI CLOCK_REALTIME only', epochNs: '1796515200000000000', utc: '2026-12-06T00:00:00Z' }

const sha = (v: Buffer | string) => createHash('sha256').update(v).digest('hex')
test('qualified two Workers admit a real reference writer and retire ownership', async ({
  page,
  browser,
}, info) => {
  await observe(page, false, true)
  const book = execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '2'])
  const smaller = execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '0'])
  const ref = execFileSync('python3', ['tests/fixtures/writers/reference.py', 'docx'])
  const result = await page.evaluate(
    async ({ book, smaller, reference, mapping, budget, limits, profile, bootstrap }) => {
      const config = {
        limits,
        budget,
        profile,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
        loadPandocWasm: async (signal: AbortSignal) =>
          new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', { signal })).arrayBuffer()),
      }
      const files = [{ relativePath: 'Book.idml', file: new Blob([Uint8Array.from(book)]) }]
      const options = { referenceDoc: { filename: 'house.docx', bytes: Uint8Array.from(reference) } }
      const hostPolicy = { idmlHeapBytes: profile.idmlHeapBytes, pandocHeapBytes: profile.pandocHeapBytes, maxSharedBytes: profile.maxSharedBytes }
      const create = (maxSharedBytes?: number) => bootstrap
        ? window.projectionSdk.createBrowserRuntime({ ...config, hostPolicy, maxSharedBytes })
        : window.projectionSdk.createQualifiedBrowserRuntime({ ...config, maxSharedBytes })
      const runtime = create()
      const runs = []
      try {
        for (const kind of ['cold', 'warm', 'warm']) {
          const start = performance.now()
          const artifact = await runtime.convert(files, mapping, { format: 'docx' }, options)
          runs.push({
            kind,
            ms: performance.now() - start,
            outputBytes: artifact.bytes.length,
            sha256: artifact.receipt.artifact.sha256,
            media: artifact.receipt.media.map((m) => ({
              hash: m.sha256,
              disposition: m.disposition,
              bytes: m.byteLength,
            })),
            receiptBytes: new TextEncoder().encode(JSON.stringify(artifact.receipt)).length,
          })
        }
      } finally {
        await Promise.all([runtime.dispose(), runtime.dispose()])
      }
      const thresholdStart = window.runtimeSamples.length
      const threshold = create(runtime.peakBytes - 1)
      let rejected, rejectedPhase, reused
      try {
        await threshold.convert(files, mapping, { format: 'docx' }, options)
      } catch (e) {
        const error = e as { code?: string, phase?: string, diagnostic?: { code: string, phase: string } }
        rejected = error.diagnostic?.code ?? error.code
        rejectedPhase = error.diagnostic?.phase ?? error.phase
        const next = await threshold.convert(
          [{ relativePath: 'smaller.idml', file: new Blob([Uint8Array.from(smaller)]) }], mapping, { format: 'markdown' })
        reused = next.receipt.artifact.sha256
      } finally {
        await threshold.dispose()
      }
      return {
        runs,
        constructor: bootstrap ? 'createBrowserRuntime' : 'createQualifiedBrowserRuntime',
        hostPolicy,
        samples: window.runtimeSamples.slice(0, thresholdStart),
        thresholdSamples: window.runtimeSamples.slice(thresholdStart),
        thresholdFinalBytes: threshold.ownedBytes,
        ownedBytes: runtime.ownedBytes,
        peakReservedBytes: runtime.peakBytes,
        rejected, rejectedPhase, reused,
      }
    },
    { book: [...book], smaller: [...smaller], reference: [...ref], mapping, budget, limits, profile: profiles.browser, bootstrap: process.env.IDMLFLOW_BOOTSTRAP_CALIBRATION === '1' },
  )
  expect(result.rejected).toBe('limit_exceeded')
  expect(result.rejectedPhase).toBe('pandoc.resources')
  expect(result.reused).toMatch(/^[0-9a-f]{64}$/)
  expect(result.thresholdFinalBytes).toBe(0)
  for (const samples of [result.samples, result.thresholdSamples]) {
    const started = samples.filter(s => s.kind === 'worker-start').map(s => s.workerId)
    const terminated = samples.filter(s => s.kind === 'worker-terminate').map(s => s.workerId)
    expect(started.every(Number.isSafeInteger)).toBe(true)
    expect(new Set(started).size).toBe(started.length)
    expect(terminated.sort()).toEqual(started.sort())
  }
  expect(result.ownedBytes).toBe(0)
  expect(result.samples.filter((s) => s.kind === 'worker-start')).toHaveLength(2)
  expect(result.samples.filter((s) => s.kind === 'vfs-retired').length).toBeGreaterThanOrEqual(4)
  expect(
    result.samples
      .filter((s) => s.kind === 'vfs-retired')
      .every((s) => (s as Sample & { remainingFiles: number }).remainingFiles === 0),
  ).toBe(true)
  expect(result.samples.filter((s) => s.kind === 'worker-terminate')).toHaveLength(2)
  expect(result.samples.filter((s) => s.kind === 'instantiated').map((s) => s.owner)).toEqual([
    'idml',
    'pandoc',
  ])
  const grants = result.samples.filter(s => s.kind === 'writer-offer') as (Sample & { bytes: number })[]
  const uses = result.samples.filter(s => s.kind === 'writer-use') as (Sample & { peak: number, live: number })[]
  expect(uses.map(s => [s.workerId, s.jobId])).toEqual(grants.map(s => [s.workerId, s.jobId]))
  expect(uses.length).toBeGreaterThanOrEqual(result.runs.length)
  for (const [i, use] of uses.entries()) {
    expect(use.peak).toBeGreaterThanOrEqual(use.live)
    expect(use.peak).toBeLessThan(grants[i].bytes)
    expect(use.live).toBeGreaterThan(0)
  }
  expect(new Set(result.runs.map(run => run.sha256)).size).toBe(1)
  for (const run of result.runs) {
    expect(run.outputBytes).toBeGreaterThan(1000)
    expect(run.media).toHaveLength(2)
    expect(run.media.every((m) => m.disposition === 'embedded')).toBe(true)
  }
  const data = {
    project: info.project.name,
    browser: browser.version(),
    platform: process.platform,
    arch: process.arch,
    bookSha256: sha(book),
    referenceSha256: sha(ref),
    reuseInputSha256: sha(smaller),
    mappingSha256: sha(JSON.stringify(mapping)),
    fixtureClock,
    profileSha256: sha(JSON.stringify(result.constructor === 'createBrowserRuntime' ? result.hostPolicy : profiles)),
    ...result,
  }
  await writeFile(info.outputPath('measurements.json'), JSON.stringify(data, null, 2) + '\n')
})

test('blocked synchronous WASM leaves the host heartbeat live across cancellation', async ({
  page,
  browser,
}, info) => {
  await observe(page, true)
  const book = execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '2'])
  const proof = await page.evaluate(
    async ({ book, limits }) => {
      const client = window.projectionSdk.createIdmlClient({
        limits,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
      })
      const input = { bytes: Uint8Array.from(book), manifest: [] }
      const own = () => performance.timeOrigin + performance.now()
      const rejected = (e: unknown) => (e instanceof DOMException ? e.name : (e as { code?: string }).code)
      try {
        const old = (await client.open(input)).value
        const abort = new AbortController(),
          ticks: number[] = []
        let aborted = 0
        const timer = setInterval(() => {
          if (!window.runtimeSamples.some((s) => s.kind === 'blocked-entry')) return
          ticks.push(own())
          if (ticks.length === 5) {
            aborted = own()
            abort.abort()
          }
        }, 15)
        let outcome
        try {
          outcome = await client.inspect(old, {}, { signal: abort.signal }).then(() => 'returned', rejected)
        } finally {
          clearInterval(timer)
        }
        const settled = own(),
          terminatedBeforeRestart = window.runtimeSamples.filter((s) => s.kind === 'worker-terminate').length
        const stale = await client.inspect(old, {}).then(() => 'returned', rejected)
        const fresh = (await client.open(input)).value
        const inspection = (await client.inspect(fresh, {})).value
        await client.release(fresh)
        return {
          outcome,
          stale,
          ticks,
          aborted,
          settled,
          terminatedBeforeRestart,
          sourceIds: inspection.sourceIds.length,
          samples: window.runtimeSamples,
        }
      } finally {
        await Promise.all([client.dispose(), client.dispose()])
      }
    },
    { book: [...book], limits },
  )
  const entry = proof.samples.find((s) => s.kind === 'blocked-entry')
  expect(entry?.jobId).toBeGreaterThan(0)
  expect(proof.ticks.filter((t) => t > entry!.at && t <= proof.aborted)).toHaveLength(5)
  expect(proof.samples.some((s) => s.kind === 'blocked-exit')).toBe(false)
  expect(
    proof.samples.some(
      (s) => s.kind === 'reply' && s.generation === entry!.generation && s.jobId === entry!.jobId,
    ),
  ).toBe(false)
  const retired = proof.samples.find((s) => s.kind === 'worker-terminate') as Sample & {
    retiredHeapBytes: number
    activeHeapBytes: number
  }
  expect(retired.retiredHeapBytes).toBeGreaterThan(0)
  expect(retired.activeHeapBytes).toBe(0)
  expect(proof).toMatchObject({ outcome: 'AbortError', stale: 'invalid_handle', terminatedBeforeRestart: 1 })
  expect(proof.settled - proof.aborted).toBeLessThan(5000)
  expect(proof.sourceIds).toBeGreaterThan(0)
  await writeFile(
    info.outputPath('cancellation.json'),
    JSON.stringify({ browser: browser.version(), ...proof }, null, 2) + '\n',
  )
})

test('current engine projects the owned embedded WMF and MathTools source selections', async ({
  page,
  browser,
}, info) => {
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => !!window.projectionSdk)
  const { readFile } = await import('node:fs/promises')
  const bytes = await readFile('tests/fixtures/synthetic/math/math.idml')
  const goldens = await Promise.all(
    [1, 2, 3].map((n) => readFile('tests/fixtures/synthetic/math/module-' + n + '.mathml', 'utf8')),
  )
  const proof = await page.evaluate(
    async ({ bytes, goldens, limits }) => {
      const client = window.projectionSdk.createIdmlClient({
        limits,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
      })
      const opts = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
      // Keep namespace URIs, attribute values, processing instructions, all scalar
      // whitespace and child order. Prefix spelling and attribute order are immaterial.
      const canonical = (xml: string) => {
        const root = new DOMParser().parseFromString(xml, 'application/xml').documentElement
        if (root.localName === 'parsererror') throw Error('Invalid MathML')
        function visit(n: Node): unknown {
          if (n.nodeType === Node.ELEMENT_NODE) {
            const e = n as Element
            return [
              e.namespaceURI,
              e.localName,
              Array.from(e.attributes)
                .filter((a) => a.namespaceURI !== 'http://www.w3.org/2000/xmlns/')
                .map((a) => [a.namespaceURI, a.localName, a.value])
                .sort(),
              Array.from(e.childNodes, visit),
            ]
          }
          return [n.nodeType, n.nodeName, n.nodeValue]
        }
        return JSON.stringify(visit(root))
      }
      try {
        const doc = (await client.open({ bytes: Uint8Array.from(bytes), manifest: [] })).value
        const compound = (await client.buildCompound(doc, opts)).value
        const sorted = (await client.buildSorted(compound, opts)).value
        const tagged = (await client.toTagged(sorted, opts)).value
        const result = (await client.projectHubPropertiesWithFontmaps(tagged, opts, [])).value
        return {
          ids: result.equations.map((e) => e.result.source.nativeId),
          math: result.equations.map((e) => e.result.mathml),
          omissions: result.mathOmissions,
          match: result.equations.map((e, i) => canonical(e.result.mathml) === canonical(goldens[i])),
        }
      } finally {
        await client.dispose()
      }
    },
    {
      bytes: [...bytes],
      goldens,
      limits: { ...limits, maxArtifactBytes: 80000000, maxXmlNodes: 200000, maxXmlDepth: 128 },
    },
  )
  expect(proof.ids).toEqual(['formula-shape', 'mt3', 'mt2'])
  expect(proof.match).toEqual([true, true, true])
  expect(proof.omissions).toHaveLength(2)
  await writeFile(
    info.outputPath('math.json'),
    JSON.stringify(
      {
        browser: browser.version(),
        input: sha(bytes),
        goldens: goldens.map(sha),
        ids: proof.ids,
        outputs: proof.math.map(sha),
        omissions: proof.omissions,
      },
      null,
      2,
    ) + '\n',
  )
})

test('unmodified browser Workers convert the common corpus cold and warm', async ({
  page,
  browser,
}, info) => {
  const workers: string[] = []
  page.on('worker', (worker) => workers.push(new URL(worker.url()).pathname))
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => !!window.projectionSdk)
  const book = execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '2'])
  const reference = execFileSync('python3', ['tests/fixtures/writers/reference.py', 'docx'])
  const proof = await page.evaluate(
    async ({ book, reference, limits, budget, profile, mapping }) => {
      const file = new Blob([Uint8Array.from(book)]),
        ref = Uint8Array.from(reference)
      const runtime = window.projectionSdk.createQualifiedBrowserRuntime({
        limits,
        budget,
        profile,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
        loadPandocWasm: async (signal) =>
          new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', { signal })).arrayBuffer()),
      })
      const runs = []
      try {
        for (const kind of ['cold', 'warm', 'warm']) {
          const start = performance.now()
          const output = await runtime.convert(
            [{ relativePath: 'Book.idml', file }],
            mapping,
            { format: 'docx' },
            { referenceDoc: { filename: 'house.docx', bytes: ref } },
          )
          runs.push({
            kind,
            ms: performance.now() - start,
            bytes: output.bytes.length,
            sha256: output.receipt.artifact.sha256,
            media: output.receipt.media.map((m) => ({ sha256: m.sha256, disposition: m.disposition })),
          })
        }
      } finally {
        await runtime.dispose()
      }
      return { runs, ownedBytes: runtime.ownedBytes }
    },
    { book: [...book], reference: [...reference], limits, budget, profile: profiles.browser, mapping },
  )
  expect(workers).toHaveLength(2)
  expect(proof.ownedBytes).toBe(0)
  for (const run of proof.runs) {
    expect(run.bytes).toBeGreaterThan(1000)
    expect(run.media.map((m) => m.disposition)).toEqual(['embedded', 'embedded'])
  }
  await writeFile(
    info.outputPath('uninstrumented.json'),
    JSON.stringify({ browser: browser.version(), workers, ...proof }, null, 2) + '\n',
  )
})

test('embedded MTEF v3/v5, font maps, operators and negative outcomes match native Rust', async ({
  page,
}, info) => {
  const policy = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
  const budget = { ...limits, maxArtifactBytes: 80000000, maxXmlNodes: 200000, maxXmlDepth: 128 }
  const cases = []
  for (const name of ['records3', 'called', 'filters', 'operators', 'truncated', 'unsupported']) {
    const bytes = execFileSync('python3', [
      '-B',
      '-c',
      'import sys;from pathlib import Path;p=Path("tests/fixtures/synthetic/math");sys.path.insert(0,str(p));from projections import package;sys.stdout.buffer.write(package((p/(sys.argv[1]+".wmf")).read_bytes()))',
      name,
    ])
    const maps =
      name === 'called'
        ? [{ uri: 'test/Owned_Font.xml', xml: '<symbols><symbol number="0061" char="Ж"/></symbols>' }]
        : []
    const native = JSON.parse(
      execFileSync(
        'rust/target/debug/examples/runtime_fixture',
        [JSON.stringify(budget), JSON.stringify([policy, maps])],
        { input: bytes, encoding: 'utf8' },
      ),
    )
    cases.push({ name, bytes: [...bytes], maps, native })
  }
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => !!window.projectionSdk)
  const actual = await page.evaluate(
    async ({ cases, budget, policy }) => {
      const client = window.projectionSdk.createIdmlClient({
        limits: budget,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
      })
      const answers = []
      try {
        for (const item of cases) {
          const d = (await client.open({ bytes: Uint8Array.from(item.bytes), manifest: [] })).value
          try {
            const c = (await client.buildCompound(d, policy)).value
            const s = (await client.buildSorted(c, policy)).value
            const t = (await client.toTagged(s, policy)).value
            const result = await client.projectHubPropertiesWithFontmaps(t, policy, item.maps)
            answers.push({
              equations: result.value.equations.map((eq) => ({
                source: eq.result.source.nativeId,
                kind: eq.sourceKind,
                mathml: eq.result.mathml,
              })),
              diagnostics: result.diagnostics.map((d) => d.code),
            })
          } finally {
            await client.release(d)
          }
        }
      } finally {
        await client.dispose()
      }
      return answers
    },
    { cases: cases.map(({ name, bytes, maps }) => ({ name, bytes, maps })), budget, policy },
  )
  const records = []
  for (const [i, c] of cases.entries()) {
    const result = actual[i]
    expect(result, c.name).toEqual(c.native)
    const wmf = result.equations.filter((eq) => eq.kind === 'embeddedWmf')
    if (['unsupported', 'truncated'].includes(c.name)) {
      expect(wmf, c.name).toHaveLength(0)
      expect(result.diagnostics, c.name).toContain(
        c.name === 'truncated' ? 'truncated_mtef' : 'unsupported_mtef_version',
      )
    } else {
      expect(wmf, c.name).toHaveLength(1)
      expect(wmf[0].source).toBe('formula-shape')
      if (c.name === 'called') expect(wmf[0].mathml).toContain('Ж</mml:mi>')
      if (c.name === 'records3') expect(wmf[0].mathml).toContain('mml:mspace')
    }
    records.push({
      name: c.name,
      input: sha(Buffer.from(c.bytes)),
      maps: sha(JSON.stringify(c.maps)),
      nativeAndWasm: sha(JSON.stringify(result)),
      diagnostics: result.diagnostics,
      equations: result.equations.map((e) => ({ source: e.source, kind: e.kind, mathml: sha(e.mathml) })),
    })
  }
  await writeFile(info.outputPath('mtef.json'), JSON.stringify(records, null, 2) + '\n')
})

test('linked resource leases and fallback share the admission boundary', async ({ page }, info) => {
  await observe(page)
  const inputs = bookFiles()
  const reference = [...execFileSync('python3', ['tests/fixtures/writers/reference.py', 'docx'])]
  const result = await page.evaluate(
    async ({ inputs, reference, limits, budget, profile, mapping }) => {
      const sdk = window.projectionSdk,
        files = inputs.map((f) => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) }))
      const config = {
        limits,
        budget,
        profile,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
        loadPandocWasm: async (signal?: AbortSignal) =>
          new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', { signal })).arrayBuffer()),
      }
      const qualified = sdk.createQualifiedBrowserRuntime(config)
      const baseline = qualified.ownedBytes
      await qualified.dispose()
      const constrained = sdk.createQualifiedBrowserRuntime({ ...config, maxSharedBytes: baseline })
      let refused
      try {
        await constrained.convert(files, mapping, { format: 'docx' })
      } catch (error) {
        refused = (error as { diagnostic?: { code: string } }).diagnostic?.code
      } finally {
        await constrained.dispose()
      }
      const workersAtRefusal = window.runtimeSamples.filter((s) => s.kind === 'worker-start').length
      const accounting = sdk.createRuntimeBudget(2_000_000)
      const source = await sdk.collectAssembly(files, { limits, accounting })
      const book = source.documents[0],
        client = sdk.createIdmlClient({ ...config, accounting }),
        port = sdk.createPandocAstPort(config)
      const leases: {
        purpose: string
        bytes: number
        owned: number
        released: boolean
        detached?: boolean
        wireCharge: number
      }[] = []
      const host: typeof book.resourceHost = {
        async read(req, signal) {
          const result = await book.resourceHost.read(req, signal)
          if (result.status !== 'ok') return result
          const reading = accounting.ownedBytes
          const row = {
            wireCharge: 0,
            purpose: req.purpose,
            bytes: result.byteLength,
            owned: source.ownedBytes,
            released: false,
            detached: false,
          }
          leases.push(row)
          return {
            ...result,
            release() {
              row.detached = result.bytes.buffer.byteLength === 0
              row.wireCharge = accounting.ownedBytes - reading
              result.release()
              row.released = true
            },
          }
        },
      }
      try {
        const input = await book.openInput()
        const d = (await client.open({ ...input, resourceHost: host }).finally(input.release)).value
        const e = (await client.buildEditorial(d, {})).value
        const m = (await client.applyMapping(e, mapping)).value
        const requirements = async () => (await client.resourceRequirements({ kind: 'mapped', id: m },
          { operation: 'preparePandoc', target: { format: 'docx' } })).value.map(need => need.resourceId)
        const beforeSupply = await requirements()
        const resourceId = beforeSupply[0]
        const entry = book.manifest.find(item => item.resourceId === resourceId)!
        const bytes = inputs.find(item => item.name === entry.relativePath)!.bytes
        const supplied = { generation: d.session, resourceId, bytes, byteLength: bytes.length }
        const sends = () => window.runtimeSamples.filter(row => row.kind === 'direct-supply')
        const retained = accounting.ownedBytes
        const tight = accounting.reserve({ held: accounting.availableBytes - 8 * bytes.length })
        let directRefusal
        try { await client.supplyResource(d, supplied) }
        catch (error) { directRefusal = (error as { diagnostic?: { code: string } }).diagnostic?.code }
        finally { tight.release() }
        const refusedDispatches = sends().length
        const afterRefusal = accounting.ownedBytes
        const successful = await client.supplyResource(d, supplied)
        const cached = !(await requirements()).includes(resourceId)
        const evicted = await client.evictResources(d, [resourceId])
        const restored = (await requirements()).includes(resourceId)
        const direct = {
          refusal: directRefusal, refusedDispatches, dispatches: sends(), byteLength: bytes.length,
          accepted: successful.value === null, cached, evicted: evicted.value === null, restored,
          refusalRetired: afterRefusal === retained, invocationRetired: accounting.ownedBytes === retained,
        }
        const output = await sdk.projectDocument(client, m, { format: 'docx' }, port, host, {
          budget, accounting,
          referenceDoc: { filename: 'house.docx', bytes: Uint8Array.from(reference) },
        })
        await client.release(d)
        source.dispose()
        return {
          direct, sharedAfterRelease: accounting.ownedBytes,
          refused,
          workersAtRefusal,
          leases,
          remaining: source.ownedBytes,
          sourceBytes: files.reduce((n, f) => n + f.file.size, 0),
          media: output.receipt.media.map((m) => ({
            path: m.originalPath,
            disposition: m.disposition,
            bytes: m.byteLength,
            sha256: m.sha256,
          })),
        }
      } finally {
        await client.dispose()
        await port.dispose()
        source.dispose()
      }
    },
    { inputs, reference, limits, budget, profile: profiles.browser, mapping: linkedMapping },
  )
  expect(result.refused).toBe('limit_exceeded')
  expect(result.workersAtRefusal).toBe(0)
  expect(result.remaining).toBe(0)
  expect(result.sharedAfterRelease).toBe(0)
  expect(result.direct).toMatchObject({
    refusal: 'limit_exceeded', refusedDispatches: 0, accepted: true, cached: true, evicted: true, restored: true,
    refusalRetired: true, invocationRetired: true,
    dispatches: [{ numberArrayBytes: result.direct.byteLength, transfers: 0 }],
  })
  const nativeTransfers = result.leases.filter(row => row.detached)
  expect(nativeTransfers).toHaveLength(2)
  expect(nativeTransfers.every(row => row.wireCharge >= 16 * row.bytes)).toBe(true)
  expect(result.leases.length).toBeGreaterThan(0)
  expect(result.leases.every((r) => r.released && r.owned >= r.bytes)).toBe(true)
  expect(result.media.filter((m) => m.disposition === 'placeholder').map((m) => m.sha256)).toEqual([null])
  expect(result.media.filter((m) => m.sha256)).toHaveLength(2)
  await writeFile(info.outputPath('resources.json'), JSON.stringify(result, null, 2) + '\n')
})

test('publication waits for final release and abort prevents a completed artifact from escaping', async ({
  page,
}) => {
  await observe(page)
  const book = [...execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '2'])]
  const outcomes = await page.evaluate(
    async ({ book, mapping, budget, limits, profile }) => {
      const results = []
      const Native = window.Worker
      for (const action of ['abort', 'dispose']) {
        let enter!: () => void, finish!: () => void
        const entered = new Promise<void>((r) => (enter = r)),
          hold = new Promise<void>((r) => (finish = r))
        window.Worker = class extends Native {
          override postMessage(
            message: { operation?: string },
            options: Transferable[] | StructuredSerializeOptions = [],
          ) {
            const transfer = Array.isArray(options) ? options : (options.transfer ?? [])
            if (message.operation === 'release') {
              enter()
              void hold.then(() => super.postMessage(message, transfer))
            } else super.postMessage(message, transfer)
          }
        }
        const runtime = window.projectionSdk.createQualifiedBrowserRuntime({
          limits,
          budget,
          profile,
          wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
          loadPandocWasm: async (signal?: AbortSignal) =>
            new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', { signal })).arrayBuffer()),
        })
        const ctl = new AbortController()
        const job = runtime
          .convert(
            [{ relativePath: 'Book.idml', file: new Blob([Uint8Array.from(book)]) }],
            mapping,
            { format: 'docx' },
            { signal: ctl.signal },
          )
          .then(
            () => 'published',
            (e) => e.name,
          )
        await entered
        if (action === 'abort') ctl.abort()
        else void runtime.dispose()
        finish()
        results.push(await job)
        await runtime.dispose()
        results.push(runtime.ownedBytes)
      }
      window.Worker = Native
      return results
    },
    { book, mapping, budget, limits, profile: profiles.browser },
  )
  expect(outcomes).toEqual(['AbortError', 0, 'AbortError', 0])
})

test('pending linked read retains admission across abort and immediate reuse', async ({ page }, info) => {
  await observe(page)
  const result = await page.evaluate(
    async ({ inputs, mapping, budget, limits, profile }) => {
      let enter!: () => void, finish!: () => void
      const entered = new Promise<void>((r) => (enter = r)),
        hold = new Promise<void>((r) => (finish = r))
      let startedReads = 0, settledReads = 0
      class HeldBlob extends Blob {
        override async arrayBuffer() {
          startedReads++
          enter()
          await hold
          try { return await super.arrayBuffer() }
          finally { settledReads++ }
        }
      }
      const files = inputs.map((f) => ({
        relativePath: f.name,
        file: new (f.name.endsWith('.idml') ? Blob : HeldBlob)([Uint8Array.from(f.bytes)]),
      }))
      const runtime = window.projectionSdk.createQualifiedBrowserRuntime({
        limits,
        budget,
        profile,
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
        loadPandocWasm: async (signal?: AbortSignal) =>
          new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', { signal })).arrayBuffer()),
      })
      const base = runtime.ownedBytes,
        ctl = new AbortController()
      const job = runtime.convert(files, mapping, { format: 'docx' }, { signal: ctl.signal }).then(
        () => 'published',
        (e) => e.name,
      )
      await entered
      const pendingReads = startedReads - settledReads
      ctl.abort()
      // Let Worker termination and document cleanup run while the native read is held.
      await new Promise((r) => setTimeout(r, 40))
      const held = runtime.ownedBytes
      const reuse = runtime.convert(files, mapping, { format: 'docx' }).then(
        () => 'published',
        (e) => e.diagnostic?.code,
      )
      finish()
      const first = await job,
        second = await reuse
      const after = runtime.ownedBytes
      const settledAfterAbort = settledReads
      const fresh = await runtime.convert(files, mapping, { format: 'docx' })
      await runtime.dispose()
      return {
        held: held > base,
        first,
        second,
        retired: after === base,
        fresh: fresh.bytes.length,
        disposed: runtime.ownedBytes,
        proof: {pendingReads, settledReads:settledAfterAbort,
          startedWorkers:window.runtimeSamples.filter(s => s.kind === 'worker-start').length,
          joinedWorkers:window.runtimeSamples.filter(s => s.kind === 'worker-terminate').length,
          outcome:first, publishedOnAbort:Number(first === 'published'), ownedAfter:runtime.ownedBytes,
          reuseSha256:fresh.receipt.artifact.sha256},
      }
    },
    { inputs: bookFiles(), mapping: linkedMapping, budget, limits, profile: profiles.browser },
  )
  expect(result).toMatchObject({
    held: true,
    first: 'AbortError',
    second: 'invalid_contract',
    retired: true,
    disposed: 0,
  })
  expect(result.fresh).toBeGreaterThan(0)
  await writeFile(info.outputPath('pending-ownership.json'),JSON.stringify(result.proof)+'\n')
})

test('a conversion without external reads fits with independently enlarged package and media ceilings', async ({ page }) => {
  await observe(page)
  const book = [...execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '2'])]
  const results = await page.evaluate(async ({ book, mapping, budget, limits, profile }) => {
    const runs = []
    const files = [{ relativePath: 'book.idml', file: new Blob([Uint8Array.from(book)]) }]
    const variants = [
      {}, { engine: { maxPackageBytes: limits.maxPackageBytes + 200_000_000 } }, { engine: { maxMediaCacheBytes: limits.maxMediaCacheBytes + 200_000_000 } },
      { engine: { maxArtifactBytes: limits.maxArtifactBytes + 200_000_000 } }, { writer: { maxInputBytes: budget.maxInputBytes + 200_000_000 } },
      { writer: { maxOutputBytes: budget.maxOutputBytes + 200_000_000 } },
    ]
    for (const { engine, writer } of variants) {
      const runtime = window.projectionSdk.createBrowserRuntime({
        hostPolicy: profile, limits: { ...limits, ...engine }, budget: { ...budget, ...writer },
        wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
        loadPandocWasm: async signal => new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', { signal })).arrayBuffer()),
      })
      let output
      try { output = await runtime.convert(files, mapping, { format: 'markdown' }) }
      finally { await runtime.dispose() }
      runs.push({ hash: output.receipt.artifact.sha256, peak: runtime.peakBytes, final: runtime.ownedBytes })
    }
    return { runs, reads: window.runtimeSamples.filter(s => s.kind === 'resource-read').length }
  }, { book, mapping, budget, limits, profile: profiles.browser })
  expect(results.reads).toBe(0)
  expect(results.runs[0].hash).toMatch(/^[0-9a-f]{64}$/)
  expect(results.runs[0].final).toBe(0)
  expect(results.runs).toEqual(Array(6).fill(results.runs[0]))
})

test('standalone writer refuses its observed allocation peak minus one before transferring output', async ({page}, info) => {
  await observe(page, false, true)
  const proof = await page.evaluate(async budget => {
    const ast = { 'pandoc-api-version': [1, 23, 1, 1] as const, meta: {}, blocks: [{t:'Para', c:[{t:'Str', c:'sea'}]}] }
    async function run(capacity: number, short: boolean) {
      const sdk = window.projectionSdk
      const ledger = sdk.createRuntimeBudget(capacity)
      const writer = sdk.createPandocAstPort({budget, loadPandocWasm: async signal =>
        new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', {signal})).arrayBuffer()) })
      const ownership = { accounting: ledger, retain(lease: { release(): void }) { lease.release() } }
      const start = window.runtimeSamples.length
      let accepted = false, reused = false, code: string | undefined, hash: string | undefined, reuseSha256: string | undefined
      try {
        try {
          const doc = await writer.exportAst(ast, 'docx', {budget}, ownership)
          accepted = doc.bytes.length > 1000
          const digest = await crypto.subtle.digest('SHA-256', new Uint8Array(doc.bytes))
          hash = Array.from(new Uint8Array(digest), b => b.toString(16).padStart(2, '0')).join('')
        } catch (error) { code = (error as {diagnostic:{code:string}}).diagnostic.code }
        if (short) {
          const out = await writer.exportAst(ast, 'markdown', {budget}, ownership)
          reused = new TextDecoder().decode(out.bytes).trim() === 'sea'
          reuseSha256 = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',new Uint8Array(out.bytes))), b => b.toString(16).padStart(2,'0')).join('')
        }
      } finally { await writer.dispose() }
      const samples = window.runtimeSamples.slice(start)
      return {accepted, code, hash, reused, reuseSha256, peak:ledger.peakBytes, final:ledger.ownedBytes,
        grants:samples.filter(s => s.kind === 'writer-offer'), uses:samples.filter(s => s.kind === 'writer-use'),
        starts:samples.filter(s => s.kind === 'worker-start').map(s => s.workerId),
        terminations:samples.filter(s => s.kind === 'worker-terminate').map(s => s.workerId)}
    }
    const ample = await run(1_000_000, false)
    return {ample, exact:await run(ample.peak, false), short:await run(ample.peak - 1, true)}
  }, budget)
  await writeFile(info.outputPath('writer-allocations.json'), JSON.stringify({ fixtureClock, ...proof }, null, 2) + '\n')
  expect(proof.ample).toMatchObject({accepted:true, final:0})
  expect(proof.ample.hash).toMatch(/^[a-f0-9]{64}$/)
  expect(proof.exact).toMatchObject({accepted:true, final:0, hash:proof.ample.hash, peak:proof.ample.peak})
  expect(proof.short).toMatchObject({accepted:false, code:'limit_exceeded', reused:true, final:0})
  const successfulUse = proof.ample.uses[0] as Sample & {peak:number,live:number}
  expect(successfulUse.live).toBeGreaterThan(1000)
  expect((proof.short.grants[0] as Sample & {bytes:number}).bytes).toBe(successfulUse.peak - 1)
  expect((proof.short.uses[0] as Sample & {live:number}).live).toBe(0)
  expect(proof.short.starts).toHaveLength(2)
  for (const row of [proof.ample, proof.exact, proof.short]) {
    expect(row.terminations).toEqual(row.starts)
    expect(row.uses.map(s => [s.workerId,s.jobId])).toEqual(row.grants.map(s => [s.workerId,s.jobId]))
  }
})

test('standalone and injected providers publish the same inspected Markdown and sidecar', async ({page},info) => {
  await observe(page)
  const book = execFileSync('python3',['tests/fixtures/writers/repeated-logo.py','2'])
  const proof = await page.evaluate(async ({book,mapping,limits,budget})=>{
    const sdk = window.projectionSdk
    const files = [{relativePath:'Book.idml',file:new Blob([Uint8Array.from(book)])}]
    const source = await sdk.collectAssembly(files,{limits})
    const client = sdk.createIdmlClient({limits,wasmAssetUrl:new URL('/wasm/idmlflow_bg.wasm',location.href)})
    const standalone = await window.createPort()
    const injected = {
      async exportAst(...args: Parameters<typeof standalone.exportAst>) {
        // A structural consumer can keep its own file snapshots. Its mutation after the underlying
        // provider completes must not change the separately published Markdown sidecar.
        const [ast,format,options] = args
        const result = await standalone.exportAst(ast,format,options)
        for (const bytes of Object.values(options.files ?? {})) bytes.fill(0)
        return result
      },
      convertMathMl:standalone.convertMathMl.bind(standalone), dispose:async()=>{},
    }
    const seen:Record<string,{outputSha256:string,outputBytes:number,inspectionSha256:string}> = {}
    async function sha(bytes:Uint8Array) {
      const digest = await crypto.subtle.digest('SHA-256',new Uint8Array(bytes))
      return Array.from(new Uint8Array(digest),v=>v.toString(16).padStart(2,'0')).join('')
    }
    try {
      const selected = source.documents[0], input = await selected.openInput()
      const doc = (await client.open(input).finally(input.release)).value
      try {
        const ed = (await client.buildEditorial(doc,{})).value, mapped = (await client.applyMapping(ed,mapping)).value
        for (const [key,provider] of Object.entries({standalone,injected})) {
          const output = await sdk.projectDocument(client,mapped,{format:'markdown'},provider,selected.resourceHost,{budget})
          const [name] = Object.keys(output.files), text = new TextDecoder().decode(output.bytes)
          if (!text.includes('Archive register') || Object.keys(output.files).length!==1 || text.split(name).length!==3)
            throw Error('Missing Markdown text, repeated image reference or sidecar')
          const image = await sha(output.files[name])
          if (output.receipt.media.length!==2 || !output.receipt.media.every(m=>m.sha256===image && m.disposition==='linked'))
            throw Error('Sidecar bytes disagree with native placements')
          seen[key] = {outputSha256:await sha(output.bytes),outputBytes:output.bytes.length,
            inspectionSha256:await sha(new TextEncoder().encode(JSON.stringify([text,name,image])))}
        }
      } finally {await client.release(doc)}
    } finally {await standalone.dispose();await client.dispose();source.dispose();await source.whenReadsSettled()}
    return seen
  },{book:[...book],mapping,limits,budget})
  expect(proof.injected).toEqual(proof.standalone)
  await writeFile(info.outputPath('providers.json'),JSON.stringify(proof)+'\n')
})
