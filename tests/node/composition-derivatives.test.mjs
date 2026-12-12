import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import test from 'node:test'
import { checkComposition, composeDocument, createIdmlClient } from '@spectral_labs/idmlflow'
import { createNodeIdmlWorkerFactory, createNodeImageConversionPort } from '@spectral_labs/idmlflow/node'

const dimension = 160
// Reuse the owned big-endian, single-strip RGB fixture's metadata, replacing its
// six original pixels with an incompressible deterministic raster.
async function swatch(seed) {
  const template = await readFile(new URL('../fixtures/images/rgb.tif', import.meta.url))
  const pixels = createHash('shake256', { outputLength: dimension * dimension * 3 })
    .update(seed)
    .digest()
  let strip = 0
  const ifd = template.readUInt32BE(4)
  for (let i = 0; i < template.readUInt16BE(ifd); i++) {
    const row = ifd + 2 + i * 12
    const tag = template.readUInt16BE(row)
    if ([256, 257, 278].includes(tag)) template.writeUInt32BE(dimension, row + 8)
    if (tag === 279) template.writeUInt32BE(pixels.length, row + 8)
    if (tag === 273) strip = template.readUInt32BE(row + 8)
  }
  assert.ok(strip > ifd)
  return new Blob([template.subarray(0, strip), pixels])
}

test('bounds cumulative verified PNGs during qualification and shares identical bytes across scoped origins', async (t) => {
  const limits = {
    maxArtifactBytes: 12_000_000,
    maxEntries: 128,
    maxExpandedBytes: 2_000_000,
    maxMediaCacheBytes: 2_000_000,
    maxPackageBytes: 1_000_000,
    maxPartBytes: 1_000_000,
    maxXmlDepth: 100,
    maxXmlNodes: 100_000,
    maxXmlTextBytes: 1_000_000,
  }
  const client = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
  const codec = createNodeImageConversionPort({
    loadWasm: () =>
      readFile(process.env.IDMLFLOW_IMAGE_WASM ?? new URL(import.meta.resolve('@imagemagick/magick-wasm/magick.wasm'))),
  })
  t.after(async () => {
    await codec.dispose()
    await client.dispose()
  })
  const pngs = []
  const options = {
    budget: { maxInputBytes: 190_000, maxOutputBytes: 12_000_000, maxFiles: 8, maxDepth: 100, maxNodes: 100_000 },
    compositionLimits: { maxSelectionBytes: 2_000_000, maxResourceReadBytes: 2_000_000 },
    imageConversion: {
      ...codec,
      async convert(...args) {
        const result = await codec.convert(...args)
        pngs.push(result.bytes.length)
        return result
      },
    },
  }
  let writes = 0
  const writer = {
    async exportAst() {
      writes++
      return { bytes: Uint8Array.of(65), runtimeVersion: '3.9', mimeType: 'text/markdown', stderr: '' }
    },
    async convertMathMl() {
      return { status: 'converted', converter: 'pandoc', runtimeVersion: '3.9', tex: 'x' }
    },
    async dispose() {},
  }
  const book = new Blob([execFileSync('python3', ['tests/fixtures/writers/book.py'])])
  const mapping = {
    rules: [
      ...['Body', 'Chapter', 'Quote', 'Items', 'Bullets'].map((name) => ({
        source: { category: 'paragraph', name },
        target: { kind: 'Para' },
      })),
      { source: { category: 'character', name: 'Term' }, target: { kind: 'Strong' } },
    ],
  }
  const rasters = await Promise.all(['one', 'two', 'three', 'four', 'five'].map(swatch))
  const request = (repeated) => ({
    target: { format: 'markdown' },
    order: { source: 'manual', modifiedByUser: false },
    referencePolicy: 'keep-text',
    occurrences: rasters.map((raster, i) => ({
      id: 'ch-' + i,
      scope: 'chapter',
      mapping,
      source: {
        files: [
          { relativePath: i + '/Book.idml', file: book },
          { relativePath: i + '/Links/plate.tif', file: repeated ? new Blob([rasters[0], Uint8Array.of(i)]) : raster },
        ],
      },
    })),
  })
  const distinct = await checkComposition(client, request(false), writer, options)
  assert.equal(distinct.exportable, false)
  assert.equal(distinct.binding, null)
  assert.equal(distinct.issues.at(-1).occurrenceId, 'ch-2')
  assert.equal(distinct.issues.at(-1).diagnostic.code, 'limit_exceeded')
  assert.deepEqual([distinct.cost.occurrencesPrepared, pngs.length, writes], [2, 3, 0])
  assert.ok(pngs.every((size) => size > 76_000 && size < 80_000))
  // Different unused trailing TIFF bytes preserve the same decoded raster and PNG.
  const repeat = request(true)
  const check = await checkComposition(client, repeat, writer, options)
  assert.equal(check.exportable, true, JSON.stringify(check.issues))
  assert.equal(writes, 0)
  const artifact = await composeDocument(client, repeat, writer, { ...options, expectedBinding: check.binding })
  const plates = artifact.receipt.occurrences.map((ch) => ch.media.find((m) => m.derivation))
  assert.equal(new Set(plates.map((m) => m.origin.id)).size, 5)
  assert.equal(new Set(plates.map((m) => m.derivation.sourceSha256)).size, 5)
  assert.equal(new Set(plates.map((m) => m.sha256)).size, 1)
  assert.deepEqual(Object.keys(artifact.files), [plates[0].filename])
  assert.equal(writes, 1)
})
