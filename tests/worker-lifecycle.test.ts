import { execFileSync } from 'node:child_process'
import { expect, test, vi } from 'vitest'
import { createIdmlClient } from '../src/index.js'
import { bytes, input, limits, TestWorker, wasm } from './fixtures/blocking-engine.js'
import type { WorkerResponse } from '../src/worker/protocol.js'
import type { TrustedModule } from '../src/worker/extensions.js'

async function setup(modules: TrustedModule[] = [], budget = limits) {
  const { installIdmlWorker } = await import('../src/worker/runtime.js')
  const workers: TestWorker[] = []
  const client = createIdmlClient({ limits: budget, workerFactory: () => {
    const worker = new TestWorker()
    workers.push(worker)
    installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm, modules })
    return worker
  } })
  return { client, workers }
}

test('abort_blocked_phase_terminates_worker', async () => {
  const { client, workers } = await setup()
  const old = (await client.open(input)).value
  const aborter = new AbortController()
  let block!: () => void
  const blocked = new Promise<void>(resolve => { block = resolve })
  const deliver = workers[0].deliver
  let late!: WorkerResponse
  workers[0].deliver = reply => {
    if (reply.kind !== 'result') return deliver(reply)
    late = reply
    block()
    return true
  }
  const job = client.inspect(old, {}, { signal: aborter.signal })
  await blocked
  await expect(client.open(input)).rejects.toMatchObject({ code: 'busy' })
  aborter.abort()
  await expect(job).rejects.toMatchObject({ name: 'AbortError' })
  expect(workers[0].terminated).toBe(1)
  const reopened = client.open(input)
  deliver(late)
  const fresh = (await reopened).value
  expect((await client.inspect(fresh, {})).value.sourceIds.length).toBeGreaterThan(0)
  await expect(client.inspect(old, {})).rejects.toMatchObject({ code: 'invalid_handle' })
  expect(bytes.byteLength).toBeGreaterThan(0)
  await client.dispose()
})

test('late_result_never_adopted', async () => {
  const worker = new TestWorker()
  const client = createIdmlClient({ limits, workerFactory: () => worker })
  const job = client.open(input)
  const current = worker.requests[0]
  const result: WorkerResponse = { ...current, kind: 'result', output: { value: { session: 1, slot: 0 },
    versions: { schemaVersion: 1, profileVersion: 1, protocolVersion: 1, engineVersion: 'test' }, diagnostics: [] } }
  const adopted: unknown[] = []
  void job.then(v => adopted.push(v), () => {})
  for (const field of ['requestId', 'sessionId', 'generation', 'jobId', 'protocolVersion']) {
    worker.deliver({ ...result, [field]: -1 })
    await Promise.resolve()
    expect(adopted).toEqual([])
  }
  await client.dispose()
  await expect(job).rejects.toMatchObject({ name: 'AbortError' })
  worker.deliver(result)
  await Promise.resolve()
  expect(adopted).toEqual([])
  await client.dispose()
  expect(worker.terminated).toBe(1)
  await expect(client.open(input)).rejects.toMatchObject({ code: 'disposed' })
})

test('release_invalidates_descendants and clients independently own their handles', async () => {
  const { client } = await setup()
  const { client: other } = await setup()
  const [a, b] = await Promise.all([client.open(input), other.open(input)])
  await expect(other.inspect(a.value, {})).rejects.toMatchObject({ code: 'invalid_handle' })
  const editorial = (await client.buildEditorial(a.value, {})).value
  const mapped = (await client.applyMapping(editorial, {})).value
  const prep = (await client.preparePandoc(mapped, {})).value
  expect((await client.releaseStage({ kind: 'editorial', id: editorial })).value).toBeNull()
  await expect(client.toPandoc(prep.id, [])).rejects.toMatchObject({ code: 'invalid_handle' })
  const compound = (await client.buildCompound(a.value, {})).value
  expect((await client.release(a.value)).versions.protocolVersion).toBe(1)
  await expect(client.compoundDocument(compound)).rejects.toMatchObject({ code: 'invalid_handle' })
  expect((await other.sourceBytes(b.value)).value).toEqual(Array.from(bytes))
  await Promise.all([client.dispose(), other.dispose()])
})

test('init failures terminate the orphan and a fresh worker verifies its own bytes', async () => {
  const { installIdmlWorker } = await import('../src/worker/runtime.js')
  const workers: TestWorker[] = []
  const changed = wasm.slice()
  changed[changed.length - 1] ^= 1
  const client = createIdmlClient({ limits, workerFactory: () => {
    const w = new TestWorker()
    workers.push(w)
    installIdmlWorker(w.workerScope, workers.length === 1 ? {} : {
      wasmBytes: () => workers.length === 2 ? changed : wasm,
    })
    return w
  } })
  for (let i = 0; i < 2; i++) {
    await expect(client.open(input)).rejects.toMatchObject({ code: 'worker_init' })
    expect(workers[i].terminated).toBe(1)
  }
  expect((await client.open(input)).value.slot).toBe(0)
  await client.dispose()
})

test('progress permits abort between actual phases and never invents a percentage', async () => {
  const { client, workers } = await setup()
  const controller = new AbortController()
  const phases: string[] = []
  await expect(client.open(input, { signal: controller.signal, onProgress(event) {
    expect(event).not.toHaveProperty('percent')
    phases.push(event.phase)
    if (event.phase === 'open') controller.abort()
  } })).rejects.toMatchObject({ name: 'AbortError' })
  expect(phases).toEqual(['initialize', 'open'])
  expect(workers[0].terminated).toBe(1)
  expect(workers[0].requests.filter(r => r.kind === 'continue')).toHaveLength(1)
  await client.dispose()
})

test('pre-copy limit rejects a large view before sending any bytes to the Worker', async () => {
  const { client, workers } = await setup()
  await expect(client.open({ ...input, bytes: new Uint8Array(limits.maxPackageBytes + 1) }))
    .rejects.toMatchObject({ code: 'limit_exceeded' })
  expect(workers).toHaveLength(0)
  await client.dispose()
})

test('registered phase modules run in order on adopted native stages and record actual inputs', async () => {
  const observed: string[] = []
  const { client } = await setup([
    { phase: 'compound', name: 'one', version: '1', parameters: { text: 'first' },
      transform(doc, config) {
        if (doc.data.phase !== 'compound') throw new Error('expected compound')
        return { phase: 'compound', edits: [{ op: 'setContent', source: doc.data.content[0].source, text: String(config.parameters.text) }] }
      } },
    { phase: 'compound', name: 'two', version: '2', sources: [{ name: 'extra', xml: '<a/>' }],
      transform(doc, config) {
        if (doc.data.phase !== 'compound') throw new Error('expected compound')
        observed.push(doc.data.content[0].text)
        return { phase: 'compound', edits: [{ op: 'setContent', source: doc.data.content[0].source, text: config.sources[0].xml }] }
      } },
    { phase: 'editorial', name: 'native-editorial', version: '1', transform(doc) {
      expect(doc.data.phase).toBe('editorial')
      return { phase: 'editorial', paragraphStyles: [] }
    } },
  ])
  const doc = (await client.open(input)).value
  const before = (await client.editorialStageBytes(doc)).value
  const built = await client.buildCompound(doc, {})
  expect(observed).toEqual(['first'])
  expect(built.extensions).toEqual([
    { name: 'one', version: '1', phase: 'compound', order: 1, parameters: { text: 'first' }, sources: [] },
    { name: 'two', version: '2', phase: 'compound', order: 2, parameters: {}, sources: [{ name: 'extra', xml: '<a/>' }] },
  ])
  const phase = (await client.phaseDocument({ kind: 'compound', id: built.value })).value
  expect(phase.data).toMatchObject({ phase: 'compound', content: [expect.objectContaining({ text: '<a/>' })] })
  await client.releaseStage(phase.stage)
  expect((await client.editorialStageBytes(doc)).value).toBe(before)
  const editor = await client.buildEditorial(doc, {})
  expect(editor.extensions?.[0].name).toBe('native-editorial')
  await client.releaseStage({ kind: 'editorial', id: editor.value })
  expect((await client.editorialStageBytes(doc)).value).toBe(before)
  await client.dispose()
})

test('modify-only modules branch from the caller variant each time and release the complete branch even on failure', async () => {
  const seen: string[] = []
  const { client } = await setup([{ phase: 'modify', name: 'suffix', version: '2', transform(doc, config) {
    if (doc.data.phase !== 'compound') throw new Error('expected compound')
    const field = doc.data.content[0]
    seen.push(field.text)
    if (config.parameters.fail) throw new Error('requested failure')
    return { phase: 'compound', edits: [{ op: 'setContent', source: field.source, text: field.text + config.parameters.suffix }] }
  } }])
  const doc = (await client.open(input)).value
  const compound = (await client.buildCompound(doc, {})).value
  const phase = (await client.phaseDocument({ kind: 'compound', id: compound })).value
  if (phase.data.phase !== 'compound') throw new Error('expected compound')
  const caller = (await client.applyPhasePatch(phase.stage, { schemaVersion: 1, generation: phase.generation,
    stage: phase.stage, patch: { phase: 'compound', edits: [{ op: 'setContent', source: phase.data.content[0].source, text: 'caller' }] },
  })).value
  if (caller.kind !== 'compound') throw new Error('expected compound')
  const before = (await client.editorialStageBytes(doc)).value
  const hashes: number[][] = []
  for (const suffix of [' A', ' B']) {
    const result = await client.modify(caller.id, {}, { moduleInputs: { suffix: { parameters: { suffix } } } })
    expect(result.extensions?.[0]).toMatchObject({ name: 'suffix', phase: 'modify', parameters: { suffix } })
    hashes.push(result.value.artifacts.find(a => a.kind === 'idml')!.bytes)
    expect((await client.editorialStageBytes(doc)).value).toBe(before)
  }
  expect(hashes[0]).not.toEqual(hashes[1])
  await expect(client.modify(caller.id, {}, { moduleInputs: { suffix: { parameters: { fail: true } } } }))
    .rejects.toMatchObject({ code: 'extension_failed' })
  expect((await client.editorialStageBytes(doc)).value).toBe(before)
  expect(seen).toEqual(['caller', 'caller', 'caller'])
  const unchanged = (await client.phaseDocument(caller)).value
  expect(unchanged.data).toMatchObject({ content: [expect.objectContaining({ text: 'caller' })] })
  await client.applyPhasePatch(caller, { stage: caller, generation: unchanged.generation, schemaVersion: 1, patch: { phase: 'compound' } })
  await client.dispose()
})

test('workspace modules receive unfiltered source identities and Rust rejects unknown or stale policies', async () => {
  const budget = { ...limits, maxPackageBytes: 100000, maxPartBytes: 100000, maxExpandedBytes: 100000, maxXmlTextBytes: 100000, maxXmlNodes: 10000 }
  const fixture = new Uint8Array(execFileSync('python3', ['tests/fixtures/synthetic/resolve/generate.py', 'ordered-stories']))
  const { client } = await setup([{ phase: 'beforeWorkspaceFilter', name: 'placement', version: '1',
    transform(boundary, config) {
      const object = boundary.objects[0]
      expect(object).toHaveProperty('nativeOnWorkspace')
      const source = config.parameters.unknown ? { ...object.source, nativeId: 'invented' } : object.source
      return { compound: boundary.compound, generation: boundary.generation + (config.parameters.stale ? 1 : 0),
        decisions: [{ source, onWorkspace: !object.nativeOnWorkspace }] }
    } }], budget)
  const doc = (await client.open({ bytes: fixture, manifest: [] })).value
  const c = (await client.buildCompound(doc, {})).value
  for (const [flag, code] of [['unknown', 'unknown_workspace_source'], ['stale', 'stale_workspace_policy']]) {
    await expect(client.buildSorted(c, {}, { moduleInputs: { placement: { parameters: { [flag]: true } } } }))
      .rejects.toMatchObject({ code })
  }
  const result = await client.buildSorted(c, {})
  const resolved = (await client.resolvedSource(result.value)).value
  const [first, ...rest] = resolved.workspace.objects
  expect(first.onWorkspace).toBe(!first.nativeOnWorkspace)
  expect(rest.every(o => o.onWorkspace === o.nativeOnWorkspace)).toBe(true)
  await client.dispose()
})

test('a factory aborting during construction cannot leak its newly created Worker', async () => {
  const w = new TestWorker()
  const controller = new AbortController()
  const client = createIdmlClient({ limits, workerFactory: () => {
    controller.abort()
    return w
  } })
  await expect(client.open(input, { signal: controller.signal })).rejects.toMatchObject({ name: 'AbortError' })
  expect(w.requests).toHaveLength(0)
  expect(w.terminated).toBe(1)
  await client.dispose()
})

test('nonserializable request data rejects without invalidating the open document', async () => {
  const { client, workers } = await setup()
  const doc = (await client.open(input)).value
  await expect(client.buildCompound(doc, { overrides: { invalid: () => true } }))
    .rejects.toMatchObject({ code: 'invalid_contract' })
  expect(workers[0].terminated).toBe(0)
  expect((await client.inspect(doc, {})).value.sourceIds.length).toBeGreaterThan(0)
  await client.dispose()
})

test('asset URL failures are typed and oversized streams are cancelled before engine startup', async () => {
  const { installIdmlWorker } = await import('../src/worker/runtime.js')
  let streamed = 0
  let cancelled = 0
  const prior = globalThis.fetch
  globalThis.fetch = async () => new Response(new ReadableStream({
    pull(c) { streamed++; c.enqueue(new Uint8Array(wasm.length + 1)) },
    cancel() { cancelled++ },
  }))
  try {
    for (const url of ['file:///missing.wasm', 'https://asset.test/large.wasm']) {
      const worker = new TestWorker()
      const client = createIdmlClient({ limits, wasmAssetUrl: new URL(url), workerFactory: () => {
        installIdmlWorker(worker.workerScope)
        return worker
      } })
      const phases: string[] = []
      await expect(client.open(input, { onProgress: p => phases.push(p.phase) })).rejects.toMatchObject({ code: 'worker_init' })
      expect(phases).toEqual(['initialize'])
      expect(worker.terminated).toBe(1)
      await client.dispose()
    }
    expect(streamed).toBeGreaterThan(0)
    expect(cancelled).toBe(1)
  } finally { globalThis.fetch = prior }
})

test('a stale handle with the exact new native session and slot never reaches a replacement Worker', async () => {
  const workers: TestWorker[] = []
  const client = createIdmlClient({ limits, workerFactory: () => {
    const w = new TestWorker()
    workers.push(w)
    return w
  } })
  async function open() {
    const job = client.open(input)
    const w = workers.at(-1)!
    w.deliver({ ...w.requests.at(-1)!, kind: 'result', output: { value: { session: 1, slot: 0 },
      versions: { schemaVersion: 1, profileVersion: 1, protocolVersion: 1, engineVersion: 'test' }, diagnostics: [] } })
    return (await job).value
  }
  const stale = await open()
  const controller = new AbortController()
  const job = client.inspect(stale, {}, { signal: controller.signal })
  controller.abort()
  await expect(job).rejects.toMatchObject({ name: 'AbortError' })
  const current = await open()
  expect(current).toEqual(stale)
  await expect(client.inspect(stale, {})).rejects.toMatchObject({ code: 'invalid_handle' })
  expect(workers[1].requests).toHaveLength(1)
  await client.dispose()
})

test('extension receipts respect the opened document budget before the module runs', async () => {
  let calls = 0
  const { client } = await setup([{ name: 'limit', version: '1', phase: 'compound', transform() {
    calls++
    return { phase: 'compound' }
  } }])
  const doc = (await client.open({ ...input, limits: { ...limits, maxArtifactBytes: 80_000 } })).value
  await expect(client.buildCompound(doc, {}, { moduleInputs: {
    limit: { sources: [{ name: 'large', xml: 'x'.repeat(80_001) }] },
  } })).rejects.toMatchObject({ code: 'limit_exceeded' })
  expect(calls).toBe(0)
  expect((await client.editorialStageBytes(doc)).value).toBe(0)
  await client.dispose()
})

test('a correlated error disguised as a success cannot resolve an OperationOutput', async () => {
  const worker = new TestWorker()
  const client = createIdmlClient({ limits, workerFactory: () => worker })
  const opened = client.open(input)
  const request = worker.requests[0]
  const message = { ...request, kind: 'result', output: { error: {
    code: 'invalid_handle', phase: 'test', message: 'bad', severity: 'error', locator: null, part: null,
  } } }
  worker.dispatchEvent(new MessageEvent('message', { data: message }))
  await expect(opened).rejects.toMatchObject({ code: 'worker_failed' })
  expect(worker.terminated).toBe(1)
  await client.dispose()
})

test('sorted, tagged and Hub registrations update the next native phase', async () => {
  const { client } = await setup([
    { name: 'sort', version: '1', phase: 'sorted', transform(doc) {
      if (doc.data.phase !== 'sorted') throw new Error('expected sorted')
      return { phase: 'sorted', options: doc.data.document.options, workspace: [] }
    } },
    { name: 'tag', version: '1', phase: 'tagged', transform(doc) {
      if (doc.data.phase !== 'tagged') throw new Error('expected tagged')
      const node = doc.data.document.nodes.findIndex(n => n.name !== null)
      return { phase: 'tagged', attributes: [{ node, attribute: 'lang', value: 'fr' }] }
    } },
    { name: 'hub', version: '1', phase: 'hub', transform: () => ({ phase: 'hub', language: 'fr-CH' }) },
  ])
  const doc = (await client.open(input)).value
  const compound = (await client.buildCompound(doc, {})).value
  const sorted = await client.buildSorted(compound, {})
  const tagged = await client.toTagged(sorted.value, {})
  const taggedView = (await client.taggedDocument(tagged.value)).value
  expect(taggedView.nodes.some(n => n.attributes['{http://www.w3.org/XML/1998/namespace}lang'] === 'fr')).toBe(true)
  const hub = await client.toHub(tagged.value, {})
  const phase = (await client.phaseDocument({ kind: 'hub', id: hub.value })).value
  expect(phase.data).toMatchObject({ phase: 'hub', xml: expect.stringContaining('xml:lang="fr-CH"') })
  expect([sorted, tagged, hub].map(r => r.extensions?.[0].name)).toEqual(['sort', 'tag', 'hub'])
  await client.releaseStage({ kind: 'compound', id: compound })
  expect((await client.editorialStageBytes(doc)).value).toBe(0)
  await client.dispose()
})

test('releasing the exposed native editorial compound forgets its Worker-owned patch aliases', async () => {
  const { StageOwnership } = await import('../src/worker/stages.js')
  const { client } = await setup()
  const doc = (await client.open(input)).value
  const root = (await client.buildEditorial(doc, {})).value
  const stage = { kind: 'editorial', id: root } as const
  const raw = (await client.editorialDocument(root)).value.resolved.workspace.compound
  const phase = (await client.phaseDocument(stage)).value
  const patched = (await client.applyPhasePatch(stage, { stage, schemaVersion: 1, generation: phase.generation,
    patch: { phase: 'editorial', paragraphStyles: [] } })).value
  const tracked = new StageOwnership()
  tracked.record(patched.id, doc, stage)
  tracked.observeEditorial(patched.id, raw)
  tracked.forget({ kind: 'compound', id: raw })
  expect(tracked.releaseRoot(patched)).toEqual(patched)
  await client.dispose()
})

test('ordinary sorting preserves adopted decisions alongside abstaining and disjoint workspace hooks', async () => {
  const budget = { ...limits, maxPackageBytes: 100000, maxPartBytes: 100000, maxExpandedBytes: 100000,
    maxXmlTextBytes: 100000, maxXmlNodes: 10000 }
  const { client } = await setup([
    { name: 'abstain', version: '1', phase: 'beforeWorkspaceFilter', transform(b) {
      return { compound: b.compound, generation: b.generation, decisions: [] }
    } },
    { name: 'disjoint', version: '1', phase: 'beforeWorkspaceFilter', transform(b) {
      const origin = b.objects.find(o => o.source.nativeId === 'origin')!
      return { compound: b.compound, generation: b.generation, decisions: [{ source: origin.source, onWorkspace: false }] }
    } },
  ], budget)
  try {
    const bytes = new Uint8Array(execFileSync('python3', ['tests/fixtures/synthetic/resolve/generate.py', 'ordered-stories']))
    const doc = (await client.open({ bytes, manifest: [] })).value
    const original = { kind: 'compound', id: (await client.buildCompound(doc, {})).value } as const
    const opts = { entrypoint: 'P003' }
    const b = (await client.beforeWorkspaceFilter(original.id, opts)).value
    const edge = b.objects.find(o => o.source.nativeId === 'edge')!
    expect(edge.nativeOnWorkspace).toBe(false)
    const next = (await client.applyPhasePatch(original, { stage: original, schemaVersion: 1, generation: b.generation,
      patch: { phase: 'compound', workspace: [{ source: edge.source, onWorkspace: true }] } })).value
    if (next.kind !== 'compound') throw new Error('expected compound')
    const adopted = (await client.beforeWorkspaceFilter(next.id, opts)).value
    const ordinary = await client.buildSorted(next.id, opts)
    const explicit = await client.buildSortedWithWorkspace(next.id, opts, {
      compound: next.id, generation: adopted.generation, decisions: [],
    })
    for (const [result, decision] of [[ordinary, true], [explicit, null]] as const) {
      const { workspace } = (await client.resolvedSource(result.value)).value
      expect(workspace.objects.find(o => o.source.nativeId === 'edge'))
        .toMatchObject({ nativeOnWorkspace: false, decision, onWorkspace: decision ?? false })
      expect(workspace.objects.find(o => o.source.nativeId === 'origin')).toMatchObject({ decision: false, onWorkspace: false })
    }
  } finally { await client.dispose() }
})

test('modify charges the returned payload, artifact metadata and extension receipts together', async () => {
  const { client } = await setup([{ name: 'annotate', version: '1', phase: 'modify', transform: () => ({ phase: 'compound' }) }])
  try {
    const maxArtifactBytes = 80_000
    const doc = (await client.open({ ...input, limits: { ...limits, maxArtifactBytes } })).value
    const c = (await client.buildCompound(doc, {})).value
    const before = (await client.editorialStageBytes(doc)).value
    const run = (count: number, reservedArtifactBytes = 0) => client.modify(c, { reservedArtifactBytes },
      { moduleInputs: { annotate: { parameters: { note: 'a'.repeat(count) } } } })
    const baseline = await run(0)
    const bytes = baseline.value.artifacts.reduce((n, a) => n + a.bytes.length, 0)
    const metadata = { ...baseline.value, artifacts: baseline.value.artifacts.map(a => ({ ...a, bytes: [] })) }
    const fixed = bytes + Buffer.byteLength(JSON.stringify(metadata)) + Buffer.byteLength(JSON.stringify(baseline.extensions))
    // The archive and the report contain no copy of this parameter; each ASCII 'a' is one receipt byte.
    const exact = maxArtifactBytes - fixed
    expect(exact).toBeGreaterThan(0)
    const fit = await run(exact)
    expect(fit.value).toEqual(baseline.value)
    for (const overflow of [1, Buffer.byteLength(JSON.stringify(metadata)) + 1]) {
      let failureCode: string | undefined
      try { await run(exact + overflow) } catch (e) { failureCode = (e as { code: string }).code }
      expect(failureCode).toBe('limit_exceeded')
      expect((await client.editorialStageBytes(doc)).value).toBe(before)
    }
    expect((await run(exact - 1, 1)).value).toEqual(baseline.value)
    await expect(run(exact, 1)).rejects.toMatchObject({ code: 'limit_exceeded' })
    expect((await client.editorialStageBytes(doc)).value).toBe(before)
    expect((await run(0)).value).toEqual(baseline.value)
  } finally { await client.dispose() }
})

test.each(['abort', 'dispose', 'crash', 'factory-abort'] as const)('async termination joins the retired worker on %s', async mode => {
  const controller = new AbortController()
  let finish!: () => void
  const worker = new TestWorker()
  const joined = new Promise<void>(resolve => { finish = resolve })
  const events: string[] = []
  worker.terminate = () => { events.push('terminate'); return joined }
  const client = createIdmlClient({ limits, workerFactory: () => {
    if (mode === 'factory-abort') controller.abort()
    return worker
  } })
  const result = client.open(input, { signal: controller.signal }).then(() => 'published', e => events.push(e.name ?? e.code))
  if (mode === 'abort') controller.abort()
  if (mode === 'crash') worker.dispatchEvent(new Event('error'))
  const closes = [client.dispose(), client.dispose()].map(close => close.then(() => events.push('disposed')))
  await new Promise(resolve => setTimeout(resolve, 5))
  expect(events).toEqual(['terminate'])
  events.push('exit'); finish()
  await Promise.all([result, ...closes])
  expect(events.slice(0, 2)).toEqual(['terminate','exit'])
  expect(events).toContain(mode === 'crash' ? 'worker_failed' : 'AbortError')
  expect(events.filter(e => e === 'disposed')).toHaveLength(2)
})

test('termination failure refuses a replacement worker and every dispose explicitly', async () => {
  let spawned = 0
  const worker = new TestWorker(), controller = new AbortController()
  worker.terminate = () => Promise.reject(new Error('join refused'))
  const client = createIdmlClient({ limits, workerFactory: () => { spawned++; return worker } })
  const result = client.open(input, { signal: controller.signal })
  controller.abort()
  await expect(result).rejects.toMatchObject({ code:'worker_failed' })
  await expect(client.open(input)).rejects.toMatchObject({ code:'worker_failed' })
  await expect(client.dispose()).rejects.toMatchObject({ code:'worker_failed' })
  await expect(client.dispose()).rejects.toMatchObject({ code:'worker_failed' })
  expect(spawned).toBe(1)
})

test('a shared signal cancels a waiting worker and invalidates its generation', async () => {
  const worker = new TestWorker(), controller = new AbortController()
  controller.signal.addEventListener('abort', event => event.stopImmediatePropagation(), { once:true })
  const client = createIdmlClient({ limits, workerFactory: () => worker })
  // This worker has no runtime; the pending request can only end via teardown.
  const pending = client.open(input, { signal:controller.signal })
  controller.abort()
  try {
    expect(worker.terminated).toBe(1)
    await expect(pending).rejects.toMatchObject({name:'AbortError'})
  } finally { await client.dispose() }
})

test('workspace hooks retire the native boundary before the sort response phase', async () => {
  const { createRuntimeBudget } = await import('../src/runtime-accounting.js')
  const { graphBytes } = await import('../src/wasm/response.js')
  const { installIdmlWorker } = await import('../src/worker/runtime.js')
  const accounting = createRuntimeBudget(1_000_000)
  const worker = new TestWorker()
  const budget = { ...limits, maxPackageBytes: 100000, maxPartBytes: 100000, maxExpandedBytes: 100000,
    maxXmlTextBytes: 100000, maxXmlNodes: 10000 }
  const client = createIdmlClient({ limits: budget, accounting, workerFactory: () => worker })
  const phase = 'buildSortedWithWorkspace'
  const usage: number[] = []
  const deliver = worker.deliver
  worker.deliver = message => {
    if (message.kind === 'progress' && message.progress.phase === phase)
      usage.push(message.responseUse!.live - graphBytes(phase, 1000))
    return deliver(message)
  }
  let combinedBytes = 0
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm, modules: [
    { name: 'abstain', version: '1', phase: 'beforeWorkspaceFilter', transform(boundary) {
      const policy = { compound: boundary.compound, generation: boundary.generation, decisions: [] }
      combinedBytes = graphBytes(policy, 1_000_000)
      return policy
    } },
  ] })
  try {
    const bytes = new Uint8Array(execFileSync('python3', ['tests/fixtures/synthetic/resolve/generate.py', 'ordered-stories']))
    const doc = (await client.open({ bytes, manifest: [] })).value
    const compound = (await client.buildCompound(doc, {})).value
    const sorted = await client.buildSorted(compound, { entrypoint: 'P003' })
    expect(sorted.extensions?.map(r => r.name)).toEqual(['abstain'])
    expect((await client.resolvedSource(sorted.value)).value.workspace.objects.length).toBeGreaterThan(0)
    expect(combinedBytes).toBeGreaterThan(0)
    expect(usage).toEqual([combinedBytes])
  } finally { await client.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})

test('workspace decision aliases retain every merged position and refuse before copying when tight', async () => {
  const { createRuntimeBudget } = await import('../src/runtime-accounting.js')
  const { graphBytes } = await import('../src/wasm/response.js')
  const { installIdmlWorker } = await import('../src/worker/runtime.js')
  const fixture = new Uint8Array(execFileSync('python3', ['tests/fixtures/synthetic/resolve/generate.py', 'ordered-stories']))
  const budget = { ...limits, maxPackageBytes: 100000, maxPartBytes: 100000, maxExpandedBytes: 100000,
    maxXmlTextBytes: 100000, maxXmlNodes: 10000 }
  const { RawEngine } = await import('../wasm/idmlflow.js')
  async function sort(count: number, allowance?: number, sortAllowance?: number) {
    const accounting = createRuntimeBudget(64_000_000)
    const worker = new TestWorker()
    let phase: string | undefined
    let observed: { live: number, peak: number } | undefined
    const deliver = worker.deliver
    worker.deliver = message => {
      if (message.kind === 'progress') {
        phase = message.progress.phase
        if (phase === 'buildSortedWithWorkspace') observed = {
          live: message.responseUse!.live - graphBytes(phase, 1024), peak: message.responseUse!.peak,
        }
      }
      return deliver(message)
    }
    const post = worker.postMessage.bind(worker)
    worker.postMessage = (message, transfers) => {
      if (message.kind === 'continue' && phase === 'extension/repeat' && allowance !== undefined)
        post({ ...message, responseBytes: allowance }, transfers)
      else if (message.kind === 'continue' && phase === 'buildSortedWithWorkspace' && sortAllowance !== undefined)
        post({ ...message, responseBytes: sortAllowance }, transfers)
      else post(message, transfers)
    }
    const raw = vi.spyOn(RawEngine.prototype, 'call')
    let mergedArrays = 0
    const originalArray = globalThis.Array
    globalThis.Array = new Proxy(originalArray, {
      construct(target, args, receiver) {
        if (phase === 'extension/repeat' && args.length === 1 && args[0] === count) mergedArrays++
        return Reflect.construct(target, args, receiver)
      },
    })
    const client = createIdmlClient({ limits: budget, accounting, workerFactory: () => worker })
    installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm, modules: [
      { name: 'repeat', version: '1', phase: 'beforeWorkspaceFilter', transform(b) {
        const source = b.objects.find(o => o.source.nativeId === 'edge')!.source
        const decision = { source, onWorkspace: true }
        return { compound: b.compound, generation: b.generation, decisions: Array(count).fill(decision) }
      } },
    ] })
    let code: string | undefined
    try {
      const doc = (await client.open({ bytes: fixture, manifest: [] })).value
      const c = (await client.buildCompound(doc, {})).value
      try { await client.buildSorted(c, { entrypoint: 'P003' }) }
      catch (cause) { code = (cause as { code: string }).code }
    } finally { globalThis.Array = originalArray; await client.dispose() }
    const nativeCalls = raw.mock.calls.filter(([name]) => name === 'buildSortedWithWorkspace').length
    raw.mockRestore()
    expect(accounting.ownedBytes).toBe(0)
    return { observed, code, nativeCalls, mergedArrays }
  }
  const one = await sort(1)
  expect(one.code).toBeUndefined()
  const count = 8192
  const many = await sort(count)
  expect(many.code).toBe('duplicate_workspace_source')
  expect(many.observed!.live).toBe(one.observed!.live + (count - 1) * 8)
  const exact = await sort(count, many.observed!.peak)
  expect(exact).toEqual(many)
  const short = await sort(count, many.observed!.peak - 1)
  expect(short).toEqual({ code: 'limit_exceeded', observed: undefined, nativeCalls: 0, mergedArrays: 0 })
  expect(many.nativeCalls).toBe(1)
  expect(many.mergedArrays).toBe(1)
  const wireShort = await sort(count, undefined, many.observed!.live + 100_000)
  expect(wireShort.code).toBe('limit_exceeded')
  expect(wireShort.nativeCalls).toBe(0)
  expect(wireShort.observed).toEqual(many.observed)
}, 30_000)

test('scoped mapping accepts only an owned editorial handle and releases its mapped descendants', async () => {
  const budget = { ...limits, maxXmlNodes: 4096, maxArtifactBytes: 4_000_000 }
  const native = new Uint8Array(execFileSync('python3', ['tests/fixtures/synthetic/pandoc/projection.py', 'pandoc-policy-pagination']))
  const { client } = await setup([], budget)
  const { client: other } = await setup()
  try {
    const doc = (await client.open({ bytes: native, manifest: [], limits: budget })).value
    const ed = (await client.buildEditorial(doc, {})).value
    const request = { profile: {}, references: 'keep-text' as const }
    await expect(other.applyMappingWith(ed, request)).rejects.toMatchObject({ code: 'invalid_handle' })
    const mapped = (await client.applyMappingWith(ed, request)).value
    const prepared = (await client.preparePandoc(mapped, {})).value
    const projected = await client.toPandoc(prepared.id, [])
    expect(projected.diagnostics).toMatchObject([{ code: 'link-page-number-text', part: 'Stories/Main.xml' }])
    await client.releaseStage({ kind: 'mapped', id: mapped })
    await expect(client.toPandoc(prepared.id, [])).rejects.toMatchObject({ code: 'invalid_handle' })
  } finally {
    await Promise.all([client.dispose(), other.dispose()])
  }
})
