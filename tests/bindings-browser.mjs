// Compare Chromium inspection with the native receipt used by the Node binding test.
import { createHash } from 'node:crypto'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright-core'
import { build, preview } from 'vite'

const root = fileURLToPath(new URL('../', import.meta.url))
const fixture = execFileSync('python3', ['tests/fixtures/synthetic/package/generate.py', 'basic'], { cwd: root })
const limits = { maxPackageBytes: 8192, maxEntries: 16, maxPartBytes: 4096, maxExpandedBytes: 8192,
  maxXmlDepth: 16, maxXmlNodes: 64, maxXmlTextBytes: 4096, maxMediaCacheBytes: 8192, maxArtifactBytes: 1048576 }
const native = JSON.parse(execFileSync(process.execPath, ['scripts/cargo.mjs', 'run', '--locked', '--quiet',
  '-p', 'idmlflow-wasm', '--example', 'inspect_fixture', '--', '[]', JSON.stringify(limits)], { cwd: root, input: fixture }))
const media = execFileSync('python3', ['tests/fixtures/synthetic/media/generate.py', 'media'], { cwd: root })
const png64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII='
const assembly = execFileSync('python3', ['tests/fixtures/assembly-zip.py'], { cwd: root, input: JSON.stringify([
  ['Books/Book.idml', media.toString('base64')], ['Books/Links/a/photo.png', png64], ['Extras/Links/a/photo.png', png64],
]) })
const dir = await mkdtemp(join(root, 'wasm/browser-'))
let browser
let server
try {
  await writeFile(join(dir, 'index.html'), '<script type="module" src="./probe.js"></script>')
  await writeFile(join(dir, 'probe.js'), `
    import { collectAssembly, createIdmlClient, loadIdmlWasm } from '@labs-spectral/idmlflow'
    import { isContract } from '@labs-spectral/idmlflow/contracts'
    import { defaultIdmlWasmUrl } from '@labs-spectral/idmlflow/wasm-url'
    window.assemblyFixture = async (raw, limits) => {
      const source = await collectAssembly([{ relativePath: 'export.zip', file: new Blob([Uint8Array.from(raw)]) }], { limits })
      const client = createIdmlClient({ limits, wasmAssetUrl: defaultIdmlWasmUrl })
      try {
        const [document] = source.documents
        const id = (await client.open(await document.openInput())).value
        const options = { entrypoint: 'P001', overrides: { 'output-items-not-on-workspace': true } }
        const compound = (await client.buildCompound(id, options)).value
        const sorted = (await client.buildSorted(compound, options)).value
        const tagged = (await client.toTagged(sorted, options)).value
        const draft = (await client.projectHubProperties(tagged, options)).value
        const needs = (await client.resourceRequirements({ kind: 'tagged', id: tagged }, { operation: 'projectHubProperties', options })).value
        return { bytes: draft.media.assets[0].bytes, sourcePath: document.relativePath,
          matched: draft.media.placements[0].resource.matchedBy, ambiguous: draft.media.placements[1].resource.placeholder,
          ownedBytes: source.ownedBytes, afterEviction: needs.map(n => n.resourceId) }
      } finally { await client.dispose(); source.dispose() }
    }
    window.inspectFixture = async (fixture, limits) => {
      const bytes = new Uint8Array(await (await fetch(defaultIdmlWasmUrl)).arrayBuffer())
      window.fetch = () => { throw new Error('Unexpected fetch from the byte loader') }
      const frame = document.body.appendChild(document.createElement('iframe'))
      const RemoteBytes = frame.contentWindow.Uint8Array
      const engines = await Promise.all([loadIdmlWasm(new RemoteBytes(bytes)), loadIdmlWasm(bytes)])
      try {
        const docs = engines.map(engine => engine.open(RemoteBytes.from(fixture), [], limits).value)
        const inspected = engines[0].inspect(docs[0], {})
        const foreign = engines[1].inspect(docs[0], {})
        const relation = { kind: 'footnote', source: 1, target: null, value: null }
        const layout = { id: 'page', top: null, width: null, height: null, page: null, rotationDegrees: null, zIndex: null }
        const signed = [Number.MIN_SAFE_INTEGER, null, Number.MAX_SAFE_INTEGER, 2 ** 53, -(2 ** 53)]
          .map(number => isContract('SourceRelation', { ...relation, number }))
        const dimensions = [null, -0.125, NaN, Infinity, -Infinity]
          .map(left => isContract('FixedLayout', { ...layout, left }))
        const clients = [0, 1].map(() => createIdmlClient({ limits, wasmAssetUrl: defaultIdmlWasmUrl }))
        try {
          const opened = await Promise.all(clients.map(client => client.open({ bytes: RemoteBytes.from(fixture), manifest: [] })))
          const workerInspection = await clients[0].inspect(opened[0].value, {})
          const compound = (await clients[0].buildCompound(opened[0].value, {})).value
          const fork = (await clients[0].forkCompound(compound)).value
          await clients[0].releaseStage({ kind: 'compound', id: fork })
          const foreignWorkerCode = await clients[0].inspect(opened[1].value, {}).then(() => null, e => e.code)
          return { inspected, foreign, signed, dimensions, workerInspection, foreignWorkerCode,
            workerHandles: opened.map(result => result.value) }
        } finally { await Promise.all(clients.map(client => client.dispose())) }
      } finally {
        engines.forEach(engine => engine.free())
        frame.remove()
      }
    }`)
  const config = { root: dir, configFile: false, logLevel: 'warn', build: { target: 'esnext' } }
  await build(config)
  server = await preview({ ...config, preview: { host: '127.0.0.1', port: 0 } })
  browser = await chromium.launch()
  const page = await browser.newPage()
  await page.goto(server.resolvedUrls.local[0])
  const result = await page.evaluate(([fixture, limits]) => window.inspectFixture(fixture, limits), [Array.from(fixture), limits])
  assert.deepEqual(result.inspected, native)
  assert.deepEqual(result.workerInspection, native)
  assert.deepEqual(result.workerHandles[0], result.workerHandles[1])
  assert.equal(result.foreignWorkerCode, 'invalid_handle')
  assert.equal(result.foreign.error.code, 'invalid_handle')
  assert.deepEqual(result.signed, [true, true, true, false, false])
  assert.deepEqual(result.dimensions, [true, true, false, false, false])
  const archive = await page.evaluate(([raw, limits]) => window.assemblyFixture(raw, limits), [Array.from(assembly), {
    ...limits, maxPackageBytes: 200000, maxXmlNodes: 10000, maxXmlTextBytes: 100000,
    maxPartBytes: 100000, maxExpandedBytes: 200000, maxArtifactBytes: 4000000,
  }])
  assert.deepEqual(archive.bytes, [...Buffer.from(png64, 'base64')])
  assert.equal(archive.sourcePath, 'Books/Book.idml')
  assert.equal(archive.matched, 'path')
  assert.equal(archive.ambiguous, 'ambiguous')
  assert.equal(archive.ownedBytes, 0)
  assert.deepEqual(archive.afterEviction, [createHash('sha256').update(JSON.stringify(['export.zip', 'Books/Links/a/photo.png'])).digest('hex')])
  console.log('Assembly ZIP read, 68 PNG bytes supplied to the dedicated Worker and evicted.')
  const manifest = JSON.parse(await readFile(join(root, 'src/wasm/asset-manifest.json'), 'utf8'))
  console.log(JSON.stringify({ chromium: browser.version(), sourceHash: native.value.sourceHash,
    sourceIds: native.value.sourceIds.length, dedicatedWorkerHandles: result.workerHandles, versions: native.versions, wasm: manifest.files['idmlflow_bg.wasm'] }))
} finally {
  await browser?.close()
  await server?.close()
  await rm(dir, { recursive: true, force: true })
}
