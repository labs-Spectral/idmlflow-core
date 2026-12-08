import { expect, test, vi } from 'vitest'
import * as jsonInput from '../src/pandoc/budget.js'
import { createIdmlClient, createRuntimeBudget } from '../src/index.js'
import { input, limits, TestWorker, wasm } from './fixtures/blocking-engine.js'
import { installIdmlWorker } from '../src/worker/runtime.js'

test('a native response offer excludes other owners without inflating measured peak', () => {
  const ledger = createRuntimeBudget(20_000)
  const source = ledger.reserve({ 'pending read': 2_000 })
  const slice = ledger.offer('native reply', ledger.availableBytes)
  expect(ledger.availableBytes).toBe(0)
  expect(ledger.peakBytes).toBe(2_000)
  expect(() => source.grow('other copy', 1)).toThrow()
  expect(() => slice.finish(18_001, 0)).toThrow()
  const retained = slice.finish(3_000, 300)
  expect(ledger.peakBytes).toBe(5_000)
  expect(ledger.ownedBytes).toBe(2_300)
  source.release()
  retained.release()
  expect(ledger.ownedBytes).toBe(0)
})

test('a clone failure after open retires the unpublished generation and permits reuse', async () => {
  const ledger = createRuntimeBudget(100_000)
  const workers: TestWorker[] = []
  const client = createIdmlClient({ limits, accounting: ledger, workerFactory: () => {
    const worker = new TestWorker()
    workers.push(worker)
    installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
    return worker
  } })
  let retained: import('../src/client.js').ResponseLease | undefined
  const doc = (await client.open(input, { retainResponse: lease => { retained = lease } })).value
  const hostBytes = ledger.ownedBytes
  expect(hostBytes).toBeGreaterThan(0)
  retained!.release()
  await client.release(doc)
  const peak = ledger.peakBytes
  expect(peak).toBeLessThan(ledger.availableBytes)
  const occupied = ledger.reserve({ other: ledger.availableBytes - peak + 1 })
  try {
    await expect(client.open(input)).rejects.toMatchObject({ code: 'limit_exceeded', phase: 'bindings' })
    expect(workers[0].terminated).toBe(1)
  } finally { occupied.release() }
  expect(ledger.ownedBytes).toBe(0)
  const fresh = (await client.open(input)).value
  expect(workers).toHaveLength(2)
  expect((await client.inspect(fresh, {})).value.sourceIds.length).toBeGreaterThan(0)
  await client.dispose()
  expect(ledger.ownedBytes).toBe(0)
})

test('escaped strings and nested arrays are charged before parsing and host serialization', async () => {
  const { NativeResponses } = await import('../src/wasm/response.js')
  const value = { text: '\n\0\t🪶'.repeat(200) }
  let nested: unknown = value
  for (let i = 0; i < 100; i++) nested = [nested]
  const json = JSON.stringify(nested)
  const wire = 4 * new TextEncoder().encode(json).length
  const meter = new NativeResponses()
  meter.grant(wire + 64)
  let parsed = false
  expect(() => meter.parse(json, (_, v) => { parsed = true; return v })).toThrow()
  expect(parsed).toBe(false)
  const pass = new NativeResponses()
  pass.grant(1_000_000)
  const result = pass.parse(json, (_, v) => v)
  const bytes = pass.clone(result)
  expect(pass.report(bytes).live).toBe(64 * 103 + 8 * 100 + 2 * (4 + value.text.length))
  const tight = new NativeResponses()
  tight.grant(Math.max(wire + bytes, bytes * 3 - 1))
  const graph = tight.parse(json, (_, v) => v)
  if (wire + bytes >= 3 * bytes) throw Error('Fixture must reach clone admission')
  expect(() => tight.clone(graph)).toThrow()
})

test('aborting or throwing inside a narrowed host-graph handoff revokes the unpublished lease', async () => {
  for (const action of ['abort', 'throw']) {
    const accounting = createRuntimeBudget(100_000)
    const worker = new TestWorker()
    installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
    const client = createIdmlClient({ limits, accounting, workerFactory: () => worker })
    const abort = new AbortController()
    let saved: import('../src/client.js').ResponseLease | undefined
    try {
      const job = client.open(input, { signal: abort.signal, retainResponse: lease => {
        saved = lease
        lease.keep()
        if (action === 'abort') abort.abort()
        else throw Error('receiver failed')
      } })
      await expect(job).rejects.toBeDefined()
      expect(() => saved!.keep()).toThrow('released')
      expect(worker.terminated).toBe(1)
      expect(accounting.ownedBytes).toBe(0)
    } finally { await client.dispose() }
  }
})

test('an idle allowance cannot combine high waters of disjoint intervals', () => {
  const ledger = createRuntimeBudget(100)
  const first = ledger.offer('first', 50)
  const idle = ledger.offer('idle', 0)
  first.finish(50, 0).release()
  const second = ledger.offer('second', 50)
  idle.finish(0, 0).release()
  second.finish(50, 0).release()
  expect(ledger.peakBytes).toBe(50)

  const outer = ledger.offer('outer', 30)
  const inner = ledger.offer('inner', 20)
  const host = ledger.reserve({ host: 8 })
  inner.finish(20, 0).release()
  host.release()
  outer.finish(30, 0).release()
  expect(ledger.peakBytes).toBe(58)
  expect(ledger.availableBytes).toBe(100)
})

test('cloning a live native field charges only scratch and recipient, and SDK additions own their source', async () => {
  const { NativeResponses, graphBytes } = await import('../src/wasm/response.js')
  const output = { value: { resourceId: 'photo', purpose: 'image', maxBytes: 100 } }
  const bytes = (value: unknown) => graphBytes(value, 1_000_000)
  const total = bytes(output), need = bytes(output.value)
  const meter = new NativeResponses()
  meter.grant(total + 2 * need)
  const parsed = meter.parse(JSON.stringify(output), (_, v) => v)
  expect(meter.clone(parsed.value)).toBe(need)
  expect(meter.report()).toEqual({ live: total, peak: total + 2 * need })
  const sdk = { ...parsed, extensions: [{ name: 'filter' }] }
  const cloned = bytes(sdk), newSource = cloned - need
  meter.grant(total + newSource + 2 * cloned)
  expect(meter.clone(sdk)).toBe(cloned)
  expect(meter.report().peak).toBe(total + newSource + 2 * cloned)
  meter.grant(total + newSource + 2 * cloned - 1)
  expect(() => meter.clone(sdk)).toThrow()

  const scoped = new NativeResponses()
  scoped.grant(100_000)
  const retire = scoped.checkpoint()
  const graph = scoped.parse(JSON.stringify(output), (_, v) => v)
  retire()
  expect(scoped.live).toBe(0)
  scoped.grant(need * 3 - 1)
  expect(() => scoped.clone(graph.value)).toThrow()
})

test('array copies own each position and one body per shared object', async () => {
  const { NativeResponses, graphBytes } = await import('../src/wasm/response.js')
  const decision = { source: { id: 'x' }, onWorkspace: true }
  const one = [decision], many = Array(128).fill(decision)
  const weight = graphBytes(one, 100_000) + (many.length - 1) * 8
  expect(graphBytes(many, 100_000)).toBe(weight)
  const exact = new NativeResponses()
  exact.grant(weight)
  exact.checkpoint()(many)
  expect(exact.live).toBe(weight)
  const short = new NativeResponses()
  short.grant(weight - 1)
  expect(() => short.checkpoint()(many)).toThrow()
  exact.grant(3 * weight)
  expect(exact.clone(many)).toBe(weight)
  exact.grant(3 * weight - 1)
  expect(() => exact.clone(many)).toThrow()

  // The wire contains distinct bodies; its parsed graph must include exactly
  // the same array-slot charge as a walk over the resulting JS graph.
  const json = JSON.stringify([decision, decision])
  const parsed = JSON.parse(json)
  const graph = graphBytes(parsed, 100_000)
  const meter = new NativeResponses()
  meter.grant(4 * new TextEncoder().encode(json).length + graph)
  meter.parse(json, (_, v) => v)
  expect(meter.live).toBe(graph)
})

test('native JSON input expands aliases within a transient allowance before the native invocation', async () => {
  const { NativeResponses } = await import('../src/wasm/response.js')
  const source = { text: '🪶\0"'.repeat(32) }, args = Array(32).fill(source)
  const wire = new TextEncoder().encode(JSON.stringify(args)).length
  const expected = 8 * wire + 128 * (1 + 2 * args.length)
  const meter = new NativeResponses()
  meter.grant(1_000_000)
  meter.checkpoint()(args)
  const retained = meter.live
  const capture = vi.spyOn(jsonInput, 'snapshotJson')
  let entered = false
  meter.grant(retained + expected - 1)
  expect(() => meter.withJsonInput(args, () => { entered = true })).toThrow()
  expect(entered).toBe(false)
  expect(capture).not.toHaveBeenCalled()
  const exact = new NativeResponses()
  exact.grant(retained + expected)
  exact.checkpoint()(args)
  exact.withJsonInput(args, snapshot => {
    expect(snapshot).toEqual(args)
    expect(snapshot[0]).not.toBe(snapshot[1])
    expect(exact.live).toBe(retained + expected)
  })
  expect(exact.live).toBe(retained)
  expect(exact.report().peak).toBe(retained + expected)
  expect(capture).toHaveBeenCalledTimes(1)
  capture.mockRestore()
})

test.each(['missing local module', 'x'.repeat(8000)])('bounds an unmetered initialization reason (%#)', async reason => {
  const worker = new TestWorker()
  installIdmlWorker(worker.workerScope, { wasmBytes: () => { throw Error(reason) } })
  const client = createIdmlClient({ limits, workerFactory: () => worker })
  try {
    const error = await client.open(input).catch(error => error)
    expect(error.code).toBe('worker_init')
    expect(error.message).toContain(reason.slice(0, 16))
    expect(error.message.length).toBeLessThan(512)
  } finally { await client.dispose() }
})
