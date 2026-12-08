import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, expect, expectTypeOf, test } from 'vitest'
import { loadIdmlWasm, type WasmEngine } from '../src/wasm/loader.js'
import { isContract, type EngineResult } from '../src/generated/contracts.js'

const fixture = execFileSync('python3', ['tests/fixtures/synthetic/package/generate.py', 'basic'])
const corpus = JSON.parse(readFileSync('tests/fixtures/index.json', 'utf8')).basic
const limits = {
  maxPackageBytes: 8192, maxEntries: 16, maxPartBytes: 4096, maxExpandedBytes: 8192,
  maxXmlDepth: 16, maxXmlNodes: 64, maxXmlTextBytes: 4096,
  maxMediaCacheBytes: 8192, maxArtifactBytes: 1_048_576,
}
let wasm: Uint8Array
let engine: WasmEngine
beforeAll(async () => {
  wasm = readFileSync('wasm/idmlflow_bg.wasm')
  engine = await loadIdmlWasm(wasm)
})
afterAll(() => engine?.free())
function success<T>(result: EngineResult<T>) {
  if ('error' in result) throw new Error(JSON.stringify(result.error))
  return result
}
function open() {
  return success(engine.open(fixture, corpus.manifest, limits))
}

test('bindings_preserve_contract_and_source_ids', () => {
  expect(createHash('sha256').update(fixture).digest('hex')).toBe(corpus.sha256)
  const native = JSON.parse(execFileSync(process.execPath, ['scripts/cargo.mjs', 'run',
    '--locked', '--quiet', '-p', 'idmlflow-wasm', '--example', 'inspect_fixture', '--',
    JSON.stringify(corpus.manifest), JSON.stringify(limits)], { input: fixture, encoding: 'utf8' }))
  const opened = open()
  expectTypeOf(opened.value).not.toBeNever()
  expectTypeOf(opened.value.session).toBeNumber()
  expect(opened.versions.schemaVersion).toBe(1)
  const inspected = success(engine.inspect(opened.value, {}))
  expect(inspected.value.sourceIds.length).toBeGreaterThan(0)
  expect(inspected.value.sourceIds).toEqual(native.value.sourceIds)
  expect(inspected).toEqual(native)
  expect(success(engine.sourceBytes(opened.value)).value).toEqual(Array.from(fixture))
  expect(isContract('Inspection', inspected.value)).toBe(true)
  expect(isContract('Versions', { ...opened.versions, schemaVersion: 2 })).toBe(false)
}, 120_000) // Includes a cold build of the native reference driver.

test('stale_handle_rejected', () => {
  const opened = open()
  const compound = success(engine.buildCompound(opened.value, {})).value
  expect(success(engine.release(opened.value)).value).toBe(null)
  expect(engine.inspect(opened.value, {})).toMatchObject({ error: { code: 'invalid_handle' } })
  expect(engine.phaseDocument({ kind: 'compound', id: compound })).toMatchObject({ error: { code: 'invalid_handle' } })
})

test('safe numbers, finite positive limits and serde field rules survive the boundary', () => {
  for (const limit of [0, -1, 1.5, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1]) {
    const invalid = { ...limits, maxEntries: limit }
    expect(isContract('Limits', invalid)).toBe(false)
    expect(engine.open(fixture, [], invalid)).toHaveProperty('error.code')
  }
  expect(isContract('Limits', { ...limits, maxEntries: Number.MAX_SAFE_INTEGER })).toBe(true)
  expect(isContract('Limits', { ...limits, typo: 1 })).toBe(false)
  expect(isContract('StyleOperation', { attrs: null })).toBe(false)
  expect(isContract('StyleOperation', { attrs: { role: 'note' } })).toBe(true)
  expect(isContract('PhaseChanges', { phase: 'editorial', paragraphStyles: [] })).toBe(true)
  expect(isContract('PhaseChanges', { phase: 'editorial', paragraph_styles: [] })).toBe(false)
})

test('every initialization verifies the supplied bytes even after an engine was loaded', async () => {
  const changed = new Uint8Array(wasm)
  changed[changed.length - 1] ^= 1
  await expect(loadIdmlWasm(changed)).rejects.toThrow(/digest|SHA-256/i)
})

test('phase patches adopt a fresh stage and modify returns ZIP bytes without changing the source', () => {
  const opened = open().value
  const compound = success(engine.buildCompound(opened, {})).value
  const stage = { kind: 'compound', id: compound } as const
  const phase = success(engine.phaseDocument(stage)).value
  if (phase.data.phase !== 'compound') throw new Error('Expected compound phase')
  const source = phase.data.content[0].source
  const patch = { schemaVersion: 1, stage, generation: phase.generation, patch: {
    phase: 'compound', edits: [{ op: 'setContent', source, text: 'Patched through WASM' }],
  } } as const
  const changed = success(engine.applyPhasePatch(stage, {
    ...patch, patch: { ...patch.patch, edits: [...patch.patch.edits] },
  })).value
  if (changed.kind !== 'compound') throw new Error('Expected patched compound')
  const updated = success(engine.phaseDocument(changed)).value
  if (updated.data.phase !== 'compound') throw new Error('Expected patched phase')
  expect(updated.data.content.some(field => field.text === 'Patched through WASM')).toBe(true)
  const exported = success(engine.modify(changed.id, {})).value
  expect(exported.artifacts.find(artifact => artifact.kind === 'idml')?.bytes.slice(0, 2)).toEqual([80, 75])
  expect(success(engine.sourceBytes(opened)).value).toEqual(Array.from(fixture))
  success(engine.release(opened))
})

test('independently loaded engines reject foreign handles, including during concurrent initialization', async () => {
  const [first, second] = await Promise.all([loadIdmlWasm(wasm), loadIdmlWasm(wasm)])
  try {
    const a = success(first.open(fixture, [], limits)).value
    const b = success(second.open(fixture, [], limits)).value
    expect(a.session).not.toBe(b.session)
    expect(second.inspect(a, {})).toMatchObject({ error: { code: 'invalid_handle' } })
  } finally {
    first.free()
    second.free()
  }
})

test('resource_required survives serialization and an exact supplied byte array satisfies the request', () => {
  const media = JSON.parse(readFileSync('tests/fixtures/index.json', 'utf8')).media
  const bytes = execFileSync('python3', ['tests/fixtures/' + media.generator, 'media'])
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=', 'base64')
  const manifest = [...media.manifest, {
    resourceId: 'photo', relativePath: 'Links/a/photo.png', byteLength: png.byteLength,
    sha256: createHash('sha256').update(png).digest('hex'),
  }]
  const doc = success(engine.open(bytes, manifest, {
    maxPackageBytes: 2_000_000, maxExpandedBytes: 8_000_000, maxPartBytes: 4_000_000, maxEntries: 500,
    maxXmlDepth: 128, maxXmlNodes: 200_000, maxXmlTextBytes: 4_000_000,
    maxArtifactBytes: 80_000_000, maxMediaCacheBytes: 128,
  })).value
  const options = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
  const compound = success(engine.buildCompound(doc, options)).value
  const sorted = success(engine.buildSorted(compound, options)).value
  const tagged = success(engine.toTagged(sorted, options)).value
  const stage = { kind: 'tagged', id: tagged } as const
  const spec = { operation: 'projectHubProperties', options } as const
  const needs = success(engine.resourceRequirements(stage, spec)).value
  expect(needs).toContainEqual({ resourceId: 'photo', purpose: 'image', maxBytes: 68 })
  expect(engine.projectHubProperties(tagged, options)).toEqual({ error: { code: 'resource_required', needs: [needs[0]] } })
  success(engine.supplyResource(doc, { generation: doc.session, resourceId: 'photo', byteLength: png.length, bytes: Array.from(png) }))
  expect(success(engine.resourceRequirements(stage, spec)).value).toEqual([])
  success(engine.projectHubProperties(tagged, options))
  success(engine.evictResources(doc, ['photo']))
  expect(success(engine.resourceRequirements(stage, spec)).value).toEqual(needs)
  success(engine.release(doc))
})

test('rejects a package exceeding its byte limit before copying it into linear memory', async () => {
  const { initSync } = await import('../wasm/idmlflow.js')
  const memory = initSync({ module: Uint8Array.of() }).memory // Web glue already initialized by the loader.
  const before = memory.buffer.byteLength
  const oversized = new Uint8Array(before + 65_536)
  expect(engine.open(oversized, [], limits)).toMatchObject({ error: { code: 'limit_exceeded', message: 'Package bytes' } })
  expect(memory.buffer.byteLength).toBe(before)
})

test('the same source exposes compatibility artifacts and the editorial Pandoc projection', () => {
  const doc = open().value
  const compound = success(engine.buildCompound(doc, {})).value
  const sorted = success(engine.buildSorted(compound, {})).value
  const resolved = success(engine.resolvedSource(sorted)).value
  expect(Object.keys(resolved.referenceGraph)).not.toContain('cyclicSeeLinks')
  const tagged = success(engine.toTagged(sorted, {})).value
  const hub = success(engine.toHub(tagged, {})).value
  expect(success(engine.toDocBook(hub, {})).value.artifacts.some(a => a.kind === 'docBookXml')).toBe(true)
  expect(success(engine.styles(hub, { profileVersion: 1, outputs: ['css'] })).value.artifacts[0].kind).toBe('css')
  expect(success(engine.artifacts({ kind: 'hub', id: hub }, { outputs: ['hubXml'] })).value.artifacts[0].kind).toBe('hubXml')
  const editorial = success(engine.buildEditorial(doc, {})).value
  const mapped = success(engine.applyMapping(editorial, {})).value
  const prepared = success(engine.preparePandoc(mapped, {})).value
  expect(success(engine.toPandoc(prepared.id, [])).value.ast).toHaveProperty('pandoc-api-version', [1, 23, 1, 1])
  success(engine.releaseStage({ kind: 'editorial', id: editorial }))
  expect(engine.toPandoc(prepared.id, [])).toMatchObject({ error: { code: 'invalid_handle' } })
  success(engine.release(doc))
})

test('checks nullable signed relation numbers and finite layout dimensions', () => {
  const relation = { kind: 'footnote', source: 1, target: null, value: null }
  for (const number of [null, 0, -1, Number.MIN_SAFE_INTEGER, Number.MAX_SAFE_INTEGER]) {
    expect(isContract('SourceRelation', { ...relation, number })).toBe(true)
  }
  for (const number of [Number.MIN_SAFE_INTEGER - 1, Number.MAX_SAFE_INTEGER + 1, 1e21, 1.5]) {
    expect(isContract('SourceRelation', { ...relation, number })).toBe(false)
  }
  const layout = { id: 'x', left: null, top: null, width: null, height: null, page: null, rotationDegrees: null, zIndex: null }
  for (const left of [null, 0, -0.125, 5.625]) {
    expect(isContract('FixedLayout', { ...layout, left })).toBe(true)
  }
  for (const left of [NaN, Infinity, -Infinity]) {
    expect(isContract('FixedLayout', { ...layout, left })).toBe(false)
    expect(isContract('CompatibilityOptions', { overrides: { nested: [left] } })).toBe(false)
  }
})

test('verifies and opens genuine Uint8Array views from other realms', async () => {
  const { runInNewContext } = await import('node:vm')
  const foreignBytes = (input: Uint8Array): Uint8Array => runInNewContext(
    'new Uint8Array(input.buffer, input.byteOffset, input.byteLength)', { input })
  const remote = await loadIdmlWasm(foreignBytes(wasm))
  try {
    const doc = success(remote.open(foreignBytes(fixture), [], limits)).value
    expect(success(remote.inspect(doc, {})).value.sourceHash).toBe(corpus.sha256)
    const forged = Object.defineProperty(new Int8Array(fixture), Symbol.toStringTag, { value: 'Uint8Array' })
    for (const view of [forged, new Uint8ClampedArray(fixture), new DataView(fixture.buffer)]) {
      expect(remote.open(view as unknown as Uint8Array, [], limits)).toHaveProperty('error.code', 'invalid_contract')
    }
    const wrongKind = new Uint8ClampedArray(wasm)
    await expect(loadIdmlWasm(wrongKind as unknown as Uint8Array)).rejects.toThrow()
    const changed = foreignBytes(new Uint8Array(wasm))
    changed[3] ^= 1
    await expect(loadIdmlWasm(changed)).rejects.toThrow(/SHA-256/)
  } finally {
    remote.free()
  }
})

test('compiled WASM audits distinct style origins and preserves their proposed rule', () => {
  const source = execFileSync('python3', ['tests/fixtures/synthetic/style-exports/role-components.py'])
  const selected = JSON.parse(readFileSync('tests/fixtures/index.json','utf8'))['style-role-components']
  expect(createHash('sha256').update(source).digest('hex')).toBe(selected.sha256)
  const document = success(engine.open(source, selected.manifest, {
    maxPackageBytes: 2_000_000, maxEntries: 500, maxPartBytes: 2_000_000, maxExpandedBytes: 8_000_000,
    maxXmlDepth: 128, maxXmlNodes: 150_000, maxXmlTextBytes: 8_000_000,
    maxMediaCacheBytes: 2_000_000, maxArtifactBytes: 6_000_000,
  })).value
  const options = {entrypoint: 'P001', overrides: {
    'output-items-not-on-workspace': true, 'hub-version': '1.0', 'discard-tagging': false,
  }}
  try {
    const compound = success(engine.buildCompound(document,options)).value
    const sorted = success(engine.buildSorted(compound,options)).value
    const tagged = success(engine.toTagged(sorted,options)).value
    const hub = success(engine.toHub(tagged,options)).value
    const collision = {selector: '.Shared.paragraph-override-1', operation: {delete:false}}
    const ordinary = {selector: '.Ink', operation: {unwrap:false}}
    const result = success(engine.styles(hub, {
      profileVersion:1, outputs:['coverageReport'], mapping:[collision,ordinary],
    }))
    const audit = JSON.parse(new TextDecoder().decode(Uint8Array.from(result.value.artifacts[0].bytes)))
    expect(audit.ambiguities).toHaveLength(1)
    expect(audit.ambiguities[0]).toMatchObject({
      tag: 'para', proposedRule: collision, generatedOverride:true,
      sourceStyles: [
        {category:'paragraph',nativeId:'ParagraphStyle/Shared'},
        {category:'paragraph',nativeId:'ParagraphStyle/Shared paragraph-override-1'},
      ],
    })
    expect(audit.covered).toContainEqual(expect.objectContaining(ordinary))
  } finally {
    success(engine.release(document))
  }
})
