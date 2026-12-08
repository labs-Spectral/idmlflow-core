import { expect, test, vi } from 'vitest'
import { collectAssembly, createIdmlClient } from '../src/index.js'
import type { ResourceHost, ResourceRequest } from '../src/resource-host.js'
import type { DocumentId } from '../src/generated/contracts.js'
import * as loader from '../src/wasm/loader.js'
import { installIdmlWorker } from '../src/worker/runtime.js'
import { ResourceRelay } from '../src/worker/resources.js'
import { TestWorker, wasm } from './fixtures/blocking-engine.js'
import { assemblyLimits as limits, file, media, png, pngWithComment, req } from './fixtures/assembly.js'

function latch() {
  let resolve!: () => void
  const promise = new Promise<void>(ready => { resolve = ready })
  return { promise, resolve }
}

async function assembly(photo = png) {
  const source = await collectAssembly([file('book.idml', media), file('Links/a/photo.png', photo),
    file('Links/b/photo.png', png)], { limits })
  const document = source.documents[0]
  return { source, document, entry: document.manifest[0], signal: new AbortController().signal }
}
async function setup(host?: (inner: ResourceHost) => ResourceHost, clientHost = false,
    options: { photo?: Uint8Array<ArrayBuffer>, maxPartBytes?: number } = {}) {
  const { source, document, entry } = await assembly(options.photo)
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const input = await document.openInput()
  const resourceHost = host ? host(input.resourceHost) : input.resourceHost
  const client = createIdmlClient({ limits, workerFactory: () => worker, resourceHost: clientHost ? resourceHost : undefined })
  const openLimits = { ...limits, maxPartBytes: options.maxPartBytes ?? limits.maxPartBytes }
  const id = (await client.open({ ...input, limits: openLimits, resourceHost: clientHost ? undefined : resourceHost })).value
  const opts = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
  const compound = (await client.buildCompound(id, opts)).value
  const sorted = (await client.buildSorted(compound, opts)).value
  const tagged = (await client.toTagged(sorted, opts)).value
  return { source, document, entry, worker, client, id, tagged, opts }
}

test('leases keep originals after transfer and release owned bytes on abort and dispose', async () => {
  const { document, entry, source, signal } = await assembly()
  const host = document.resourceHost
  const controller = new AbortController()
  const need = req(entry.resourceId, png.length)
  const read = await host.read(need, controller.signal)
  if (read.status !== 'ok') throw Error('expected an ok lease')
  expect(read).toMatchObject({ ...need, status: 'ok', ownership: 'transfer', byteLength: png.length })
  const transferred = structuredClone(read.bytes, { transfer: [read.bytes.buffer as ArrayBuffer] })
  expect(read.bytes.byteLength).toBe(0)
  expect(transferred).toEqual(png)
  expect(source.ownedBytes).toBe(png.length)
  controller.abort()
  expect(source.ownedBytes).toBe(0)
  read.release()
  const next = await host.read(need, signal)
  if (next.status !== 'ok') throw Error('expected the original to remain readable')
  expect(next.bytes).toEqual(png)
  expect((await host.read({ ...need, maxBytes: png.length-1 }, signal)).status).toBe('limit')
  source.dispose()
  source.dispose()
  expect(source.ownedBytes).toBe(0)
  expect((await host.read(need, signal)).status).toBe('cancelled')
  next.release()
})

test('native preflight supplies only the authorized image and evicts its temporary cache', async () => {
  const seen: ResourceRequest[] = []
  const s = await setup(host => ({ async read(request, signal) {
    seen.push(request)
    return host.read(request, signal)
  } }), true)
  try {
    const draft = await s.client.projectHubPropertiesWithFontmaps(s.tagged, s.opts, [])
    expect(draft.value.media.assets[0].bytes).toEqual([...png])
    expect(draft.value.media.placements[1].resource.placeholder).toBe('ambiguous')
    expect(seen.map(r => r.resourceId)).toEqual([s.entry.resourceId])
    const run = s.worker.requests.find(r => r.kind === 'run' && r.operation === 'projectHubPropertiesWithFontmaps')!
    expect(seen[0]).toMatchObject({ sessionId: run.sessionId, generation: run.generation, jobId: run.jobId })
    expect(s.source.ownedBytes).toBe(0)
    const remaining = await s.client.resourceRequirements({ kind: 'tagged', id: s.tagged }, {
      operation: 'projectHubPropertiesWithFontmaps', options: s.opts, fontmaps: [],
    })
    expect(remaining.value.map(r => r.resourceId)).toEqual([s.entry.resourceId])
  } finally { await s.client.dispose(); s.source.dispose() }
})

test.each(['assembly', 'custom'] as const)('opened part limit bounds the %s host before any read', async provider => {
  const maxPartBytes = 7000 // The largest native XML part in this fixture is 6900 bytes.
  for (const photo of [pngWithComment('x'.repeat(7000)), png]) {
    const seen: string[] = []
    const s = await setup(host => ({ async read(request, signal) {
      seen.push(request.resourceId)
      if (provider === 'assembly') return host.read(request, signal)
      return { ...request, status: 'ok', byteLength: photo.length, bytes: photo.slice(),
        ownership: 'transfer', release() {} }
    } }), provider === 'custom', { photo, maxPartBytes })
    try {
      const needs = await s.client.resourceRequirements({ kind: 'tagged', id: s.tagged }, {
        operation: 'projectHubProperties', options: s.opts,
      })
      expect(needs.value).toEqual([{ resourceId: s.entry.resourceId, purpose: 'image', maxBytes: photo.length }])
      expect(photo.length).toBeLessThan(limits.maxMediaCacheBytes)
      const operation = s.client.projectHubProperties(s.tagged, s.opts)
      if (photo.length > maxPartBytes) {
        const outcome = await operation.then(() => 'admitted', error => error.code)
        expect({ outcome, hostReads: seen.length }).toEqual({ outcome: 'resource_limit', hostReads: 0 })
      } else {
        expect((await operation).value.media.assets[0].bytes).toEqual([...photo])
        expect(seen).toEqual([s.entry.resourceId])
      }
      expect(s.source.ownedBytes).toBe(0)
    } finally { await s.client.dispose(); s.source.dispose() }
  }
})

test('late_supply_rejected without native cache mutation', async () => {
  const s = await setup(host => ({ async read(request, signal) {
    const reply = await host.read(request, signal)
    return { ...reply, generation: request.generation - 1 }
  } }))
  try {
    await expect(s.client.projectHubProperties(s.tagged, s.opts)).rejects.toMatchObject({ code: 'stale_generation' })
    expect(s.source.ownedBytes).toBe(0)
    const remaining = await s.client.resourceRequirements({ kind: 'tagged', id: s.tagged }, { operation: 'projectHubProperties', options: s.opts })
    expect(remaining.value.map(r => r.resourceId)).toEqual([s.entry.resourceId])
  } finally { await s.client.dispose(); s.source.dispose() }
})

test('abort during a suspended host read rejects concurrent work and drops a late reply', async () => {
  const started = latch()
  const finish = latch()
  const ended = latch()
  const s = await setup(host => ({ async read(request, signal) {
    const lease = await host.read(request, signal)
    started.resolve()
    await finish.promise
    ended.resolve()
    return lease
  } }))
  const controller = new AbortController()
  const job = s.client.toHub(s.tagged, s.opts, { signal: controller.signal })
  await started.promise
  await expect(s.client.inspect(s.id, {})).rejects.toMatchObject({ code: 'busy' })
  controller.abort()
  await expect(job).rejects.toMatchObject({ name: 'AbortError' })
  expect(s.source.ownedBytes).toBe(0)
  finish.resolve()
  await ended.promise
  expect(s.worker.requests.some(r => r.kind === 'resourceReply')).toBe(false)
  await s.client.dispose()
  s.source.dispose()
})

test('repeated_need_makes_no_progress and late replay retains the same invocation', async () => {
  const document = { session: 7, slot: 0 } as DocumentId
  const need = { resourceId: 'item', purpose: 'image' as const, maxBytes: 1 }
  const reads: string[] = []
  const evicted: string[][] = []
  const relay = new ResourceRelay(document, 1, {
    preflight: () => [], read: async request => { reads.push(request.resourceId); return Uint8Array.of(17) },
    supply: () => {}, evict: ids => { evicted.push(ids) },
  })
  let calls = 0
  const invoke = () => { calls++; throw { code: 'resource_required', needs: [need] } }
  await expect(relay.run({ kind: 'document', id: document }, { operation: 'buildEditorial', profile: {} }, invoke))
    .rejects.toMatchObject({ code: 'resource_no_progress' })
  expect(calls).toBe(2)
  expect(reads).toEqual(['item'])
  expect(evicted).toEqual([['item']])
})

test('native late need replays the same prepared call under the reserved job', async () => {
  const original = loader.loadIdmlWasm
  const calls: unknown[][] = []
  // Suppress only the prediction. Both executions, the late need and the cache are real WASM.
  const mock = vi.spyOn(loader, 'loadIdmlWasm').mockImplementation(async bytes => {
    const engine = await original(bytes)
    return { ...engine, resourceRequirements(stage, spec) {
      const result = engine.resourceRequirements(stage, spec)
      return spec.operation === 'projectHubProperties' && !('error' in result) ? { ...result, value: [] } : result
    }, projectHubProperties(...args) { calls.push(args); return engine.projectHubProperties(...args) } }
  })
  try {
    const s = await setup()
    try {
      const draft = await s.client.projectHubProperties(s.tagged, s.opts)
      expect(draft.value.media.assets[0].bytes).toEqual([...png])
      expect(calls).toHaveLength(2)
      expect(calls[0][0]).toBe(calls[1][0])
      expect(calls[0][1]).toBe(calls[1][1])
      const last = s.worker.requests.at(-1)!
      expect(last.kind).toBe('resourceReply')
      const job = s.worker.requests.filter(r => r.jobId === last.jobId)
      expect(job.filter(r => r.kind === 'run')).toHaveLength(1)
      expect(job.filter(r => r.kind === 'resourceReply')).toHaveLength(1)
      expect(new Set(job.map(r => r.generation)).size).toBe(1)
    } finally { await s.client.dispose(); s.source.dispose() }
  } finally { mock.mockRestore() }
})

test.each(['missing', 'ambiguous', 'limit', 'cancelled'] as const)('retains the host refusal %s and publishes no draft', async status => {
  const s = await setup(() => ({ async read(request) {
    return { ...request, status, diagnostic: {
      phase: 'resources', code: 'test', severity: 'error', message: 'image unavailable', part: null, locator: null,
    } }
  } }))
  try {
    await expect(s.client.projectHubProperties(s.tagged, s.opts)).rejects.toMatchObject({ code: 'resource_' + status })
    expect(s.source.ownedBytes).toBe(0)
  } finally { await s.client.dispose(); s.source.dispose() }
})

test('rejects excess requests before a new read and evicts the earlier temporary supply', async () => {
  const document = { session: 1, slot: 0 } as DocumentId
  const first = { resourceId: 'one', maxBytes: 1, purpose: 'transform' as const }
  const seen: string[] = []
  const evicted: string[][] = []
  const relay = new ResourceRelay(document, 1, { preflight: () => [first],
    read: async n => { seen.push(n.resourceId); return Uint8Array.of(1) },
    supply: () => {}, evict: ids => { evicted.push(ids) },
  })
  await expect(relay.run({ kind: 'document', id: document }, { operation: 'buildEditorial', profile: {} }, () => {
    throw { code: 'resource_required', needs: [{ ...first, resourceId: 'two' }] }
  })).rejects.toMatchObject({ code: 'limit_exceeded' })
  expect(seen).toEqual(['one'])
  expect(evicted).toEqual([['one']])
})

test('Rust resolves local, parent and sibling paths for each IDML and refuses a relative escape', async () => {
  const { execFileSync } = await import('node:child_process')
  const idml = new Uint8Array(execFileSync('python3', ['tests/fixtures/assembly-links.py'], { input: media }))
  const shared = ['Book/Shared/unique.gif', 'Book/common.png', 'Other/unique.gif', 'Other/common.png', 'outside.jpg']
  const locals = ['Book/First/Links/a/photo.png', 'Book/Second/Links/a/photo.png']
  const source = await collectAssembly([file('Book/First/a.idml',idml),file('Book/Second/b.idml',idml),
    ...[...shared,...locals].map(name => file(name,png))], { limits })
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const client = createIdmlClient({ limits, workerFactory: () => worker })
  try {
    for (const [index, document] of source.documents.entries()) {
      const doc = (await client.open(await document.openInput())).value
      const options = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
      const c = (await client.buildCompound(doc, options)).value
      const s = (await client.buildSorted(c, options)).value
      const t = (await client.toTagged(s, options)).value
      const result = await client.resourceRequirements({ kind: 'tagged', id: t }, { operation: 'toHub', options })
      const needed = new Set(result.value.map(n => n.resourceId))
      const paths = document.manifest.filter(e => needed.has(e.resourceId)).map(e => e.relativePath).sort()
      expect(paths).toEqual([locals[index], 'Book/Shared/unique.gif','Book/common.png'].sort())
      await client.release(doc)
    }
  } finally { await client.dispose(); source.dispose() }
})

test('modify replay keeps the prepared branch and exact receipt reservation and runs its trusted hook once', async () => {
  const original = loader.loadIdmlWasm
  const argumentsSeen: Parameters<Awaited<ReturnType<typeof original>>['modify']>[] = []
  const document = await assembly()
  const mock = vi.spyOn(loader, 'loadIdmlWasm').mockImplementation(async bytes => {
    const engine = await original(bytes)
    return { ...engine, modify(...args) {
      argumentsSeen.push(args)
      if (argumentsSeen.length === 1) return { error: { code: 'resource_required',
        needs: [{ resourceId: document.entry.resourceId, purpose: 'transform', maxBytes: png.length }] } }
      return engine.modify(...args)
    } }
  })
  let hooks = 0
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm, modules: [
    { name: 'identity', version: '1', phase: 'modify', transform() { hooks++; return { phase: 'compound', edits: [] } } },
  ] })
  const client = createIdmlClient({ limits, workerFactory: () => worker })
  try {
    const id = (await client.open(await document.document.openInput())).value
    const compound = (await client.buildCompound(id, {})).value
    const before = (await client.editorialStageBytes(id)).value
    const output = await client.modify(compound, { reservedArtifactBytes: 41 })
    expect(hooks).toBe(1)
    expect(argumentsSeen).toHaveLength(2)
    expect(argumentsSeen[0][0]).toBe(argumentsSeen[1][0])
    expect(argumentsSeen[0][1]).toBe(argumentsSeen[1][1])
    expect(argumentsSeen[0][0]).not.toEqual(compound)
    expect(argumentsSeen[0][1].reservedArtifactBytes).toBe(41 + new Blob([JSON.stringify(output.extensions)]).size)
    expect((await client.editorialStageBytes(id)).value).toBe(before)
    expect(output.value.artifacts.some(a => a.kind === 'idml')).toBe(true)
  } finally { await client.dispose(); document.source.dispose(); mock.mockRestore() }
})

test('an ok reply with a different length releases its lease without entering native cache', async () => {
  const s = await setup(host => ({ async read(request, signal) {
    const reply = await host.read(request, signal)
    return reply.status === 'ok' ? { ...reply, byteLength: reply.byteLength + 1 } : reply
  } }))
  try {
    await expect(s.client.projectHubProperties(s.tagged, s.opts)).rejects.toMatchObject({ code: 'invalid_resource' })
    expect(s.source.ownedBytes).toBe(0)
    const needs = await s.client.resourceRequirements({ kind: 'tagged', id: s.tagged }, { operation: 'toHub', options: s.opts })
    expect(needs.value.map(need => need.resourceId)).toEqual([s.entry.resourceId])
  } finally { await s.client.dispose(); s.source.dispose() }
})

test('actual resource transfer and JSON expansion are reserved before native supply and retired per invocation', async () => {
  const { createRuntimeBudget } = await import('../src/runtime-accounting.js')
  const accounting = createRuntimeBudget(1_000_000)
  const { source, document } = await assembly()
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const client = createIdmlClient({ limits, accounting, workerFactory: () => worker })
  const reads: number[] = []
  const transfers: number[] = []
  let congested = false
  let tight: ReturnType<typeof accounting.reserve> | undefined
  const post = worker.postMessage.bind(worker)
  worker.postMessage = (message, transfer) => {
    if (message.kind === 'resourceReply' && 'bytes' in message.supply) transfers.push(accounting.ownedBytes)
    post(message, transfer)
  }
  try {
    const input = await document.openInput()
    const id = (await client.open({ ...input, resourceHost: { read(request, signal) {
      reads.push(accounting.ownedBytes)
      if (congested) tight = accounting.reserve({ other: accounting.availableBytes - 16 * png.length })
      return document.resourceHost.read(request, signal)
    } } })).value
    const opts = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
    const c = (await client.buildCompound(id, opts)).value
    const s = (await client.buildSorted(c, opts)).value
    const tagged = (await client.toTagged(s, opts)).value
    const retained = accounting.ownedBytes
    const draft = () => client.projectHubProperties(tagged, opts)
    for (let i = 0; i < 2; i++) {
      expect((await draft()).value.media.assets[0].bytes).toEqual([...png])
      expect(accounting.ownedBytes).toBe(retained)
    }
    expect(reads).toHaveLength(2)
    expect(reads.every(v => v >= retained + png.length)).toBe(true)
    expect(transfers).toHaveLength(2)
    expect(transfers.every(v => v >= retained + 17 * png.length)).toBe(true)
    congested = true
    try { await expect(draft()).rejects.toMatchObject({ code: 'limit_exceeded' }) }
    finally { tight!.release() }
    expect(transfers).toHaveLength(2)
    expect(accounting.ownedBytes).toBe(retained)
    await client.release(id)
  } finally { await client.dispose(); source.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})

test('a cancelled accounted client joins its Worker and late provider before admitting a replacement', async () => {
  const { createRuntimeBudget } = await import('../src/runtime-accounting.js')
  const accounting = createRuntimeBudget(1_000_000)
  const { source, document } = await assembly()
  const entered = latch(), read = latch(), terminated = latch()
  const workers: TestWorker[] = []
  const client = createIdmlClient({ limits, accounting, workerFactory: () => {
    const worker = new TestWorker()
    installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
    if (!workers.length) worker.terminate = () => terminated.promise
    workers.push(worker)
    return worker
  } })
  try {
    const input = await document.openInput()
    const id = (await client.open({ ...input, resourceHost: { async read(req, signal) {
      entered.resolve()
      await read.promise
      return document.resourceHost.read(req, signal)
    } } })).value
    const opts = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
    const c = (await client.buildCompound(id, opts)).value
    const s = (await client.buildSorted(c, opts)).value
    const t = (await client.toTagged(s, opts)).value
    const retained = accounting.ownedBytes
    const abort = new AbortController()
    const job = client.projectHubProperties(t, opts, { signal: abort.signal }).then(() => 'published', e => e.name)
    await entered.promise
    // Another client can run while the provider is suspended. Its synchronous
    // response owns only the remaining headroom; the first read stays charged.
    const otherWorker = new TestWorker()
    installIdmlWorker(otherWorker.workerScope, { wasmBytes: () => wasm })
    const other = createIdmlClient({ limits, accounting, workerFactory: () => otherWorker })
    const before = accounting.ownedBytes
    let observed = false
    const post = otherWorker.postMessage.bind(otherWorker)
    otherWorker.postMessage = (msg, transfers) => {
      if (msg.kind === 'continue' && msg.responseBytes !== undefined) {
        expect(accounting.ownedBytes).toBeGreaterThanOrEqual(before)
        expect(accounting.availableBytes).toBe(0)
        expect(() => accounting.reserve({ 'pending provider copy': 1 })).toThrow()
        observed = true
      }
      post(msg, transfers)
    }
    try {
      const doc = (await other.open(input)).value
      expect((await other.inspect(doc, {})).value.sourceIds.length).toBeGreaterThan(0)
      expect(observed).toBe(true)
    } finally { await other.dispose() }
    expect(accounting.ownedBytes).toBe(before)
    abort.abort()
    const fresh = client.open(input)
    terminated.resolve()
    await new Promise(r => setTimeout(r, 5))
    expect(workers).toHaveLength(1)
    expect(accounting.ownedBytes).toBeGreaterThanOrEqual(retained + png.length)
    read.resolve()
    expect(await job).toBe('AbortError')
    await client.release((await fresh).value)
    expect(workers).toHaveLength(2)
    expect(workers[0].requests.some(r => r.kind === 'resourceReply')).toBe(false)
  } finally { read.resolve(); terminated.resolve(); await client.dispose(); source.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})

test('direct resource supply charges its known-length clone and wire before Worker dispatch', async () => {
  const { createRuntimeBudget } = await import('../src/runtime-accounting.js')
  const accounting = createRuntimeBudget(1_000_000)
  const { source, document, entry } = await assembly()
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const client = createIdmlClient({ limits, accounting, workerFactory: () => worker })
  try {
    const doc = (await client.open(await document.openInput())).value
    const supply = { generation: doc.session, resourceId: entry.resourceId, bytes: [...png], byteLength: png.length }
    const tight = accounting.reserve({ other: accounting.availableBytes - 8 * png.length })
    try { await expect(client.supplyResource(doc, supply)).rejects.toThrow() }
    finally { tight.release() }
    expect(worker.requests.some(r => r.kind === 'run' && r.operation === 'supplyResource')).toBe(false)
    expect((await client.supplyResource(doc, supply)).value).toBeNull()
    await client.evictResources(doc, [entry.resourceId])
  } finally { await client.dispose(); source.dispose() }
  expect(accounting.ownedBytes).toBe(0)
})

test('standalone direct resource supply keeps native validation and eviction', async () => {
  const s = await setup()
  try {
    const supply = { generation: s.id.session, resourceId: s.entry.resourceId, bytes: [...png], byteLength: png.length }
    await expect(s.client.supplyResource(s.id, { ...supply, byteLength: png.length - 1 })).rejects.toMatchObject({ phase: 'resources' })
    expect((await s.client.supplyResource(s.id, supply)).value).toBeNull()
    expect((await s.client.evictResources(s.id, [s.entry.resourceId])).value).toBeNull()
  } finally { await s.client.dispose(); s.source.dispose() }
})

test('a resource view cannot transfer an oversized backing store by shadowing buffer metadata', async () => {
  let releases = 0
  const s = await setup(() => ({ async read(request) {
    const backing = new Uint8Array(png.length + 1000)
    backing.set(png)
    const bytes = backing.subarray(0, png.length)
    Object.defineProperty(bytes, 'buffer', { value: png.slice().buffer })
    return { ...request, status: 'ok', ownership: 'transfer', byteLength: png.length, bytes,
      release() { releases++ } }
  } }))
  try {
    await expect(s.client.projectHubProperties(s.tagged, s.opts)).rejects.toMatchObject({ code: 'invalid_resource' })
    expect(s.worker.requests.some(r => r.kind === 'resourceReply' && 'bytes' in r.supply)).toBe(false)
    expect(releases).toBe(1)
  } finally { await s.client.dispose(); s.source.dispose() }
})

test('a failed resource-reply dispatch retires its outstanding response offer', async () => {
  const { createRuntimeBudget } = await import('../src/runtime-accounting.js')
  const accounting = createRuntimeBudget(1_000_000)
  const { source, document } = await assembly()
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
  const client = createIdmlClient({ limits, accounting, workerFactory: () => worker })
  const post = worker.postMessage.bind(worker)
  worker.postMessage = (message, transfers) => {
    if (message.kind === 'resourceReply' && 'bytes' in message.supply) throw new Error('undeliverable resource')
    post(message, transfers)
  }
  try {
    const id = (await client.open(await document.openInput())).value
    const opts = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
    const c = (await client.buildCompound(id, opts)).value
    const s = (await client.buildSorted(c, opts)).value
    const t = (await client.toTagged(s, opts)).value
    await expect(client.projectHubProperties(t, opts)).rejects.toMatchObject({ code: 'worker_failed' })
    expect(worker.terminated).toBe(1)
  } finally { await client.dispose(); source.dispose() }
  expect(accounting.availableBytes).toBe(1_000_000)
})
