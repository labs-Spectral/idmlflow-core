// Copied to each unrelated consumer cwd. Bare imports resolve only from that consumer.
import assert from 'node:assert/strict'
import { readFile, writeFile } from 'node:fs/promises'
import { createHash } from 'node:crypto'
import { collectAssembly, createIdmlClient, projectDocument } from '@spectral_labs/idmlflow'
import { createNodeIdmlWorkerFactory, createNodeImageConversionPort, createNodePandocAstPort } from '@spectral_labs/idmlflow/node'
import init, { RawEngine } from '@spectral_labs/idmlflow/wasm'
import { defaultIdmlWasmUrl } from '@spectral_labs/idmlflow/wasm-url'

const [asset, imageAsset, out] = process.argv.slice(2)
const idmlWasm = new Uint8Array(await readFile(defaultIdmlWasmUrl))
await init({ module_or_path: idmlWasm })
new RawEngine().free()

const { engine: limits, pandoc: budget, timeoutMs } = JSON.parse(await readFile('profile.json'))
const bytes = new Uint8Array(await readFile('Book.idml')),
  reference = new Uint8Array(await readFile('house.docx'))
const mapping = JSON.parse(await readFile('mapping.json'))
const client = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
const port = createNodePandocAstPort({ budget, timeoutMs, pandocWasmPath: asset })
const hash = (bytes) => createHash('sha256').update(bytes).digest('hex')
const rows = []
const startRss = process.memoryUsage.rss()
let imageLoads = 0, image
const codec = createNodeImageConversionPort({ loadWasm: async signal => {
  imageLoads++
  return readFile(imageAsset, { signal })
} })
try {
  for (const kind of ['cold', 'warm', 'warm']) {
    const start = performance.now(),
      rss = [process.memoryUsage.rss()]
    const interval = setInterval(() => rss.push(process.memoryUsage.rss()), 20)
    try {
      const doc = (await client.open({ bytes, manifest: [] })).value
      const inspected = (await client.inspect(doc, {})).value
      const ed = (await client.buildEditorial(doc, {})).value
      const mapped = (await client.applyMapping(ed, mapping)).value
      const artifact = await projectDocument(
        client,
        mapped,
        { format: 'docx' },
        port,
        {
          read() {
            throw Error('unexpected external resource')
          },
        },
        { budget, imageConversion: codec, referenceDoc: { filename: 'house.docx', bytes: reference } },
      )
      assert.equal(artifact.receipt.media.length, 2)
      assert.ok(artifact.receipt.media.every((m) => m.disposition === 'embedded'))
      await writeFile('node-output.docx', artifact.bytes)
      const saved = await readFile('node-output.docx')
      assert.deepEqual(artifact.receipt.artifact, { byteLength: saved.length, sha256: hash(saved) })
      await client.release(doc)
      rows.push({
        kind,
        idmlWorker: kind === 'cold' ? 'new' : 'reused',
        pandocPort: kind === 'cold' ? 'new' : 'reused',
        pandocReactor: 'fresh supervised process for each conversion',
        ms: performance.now() - start,
        hostRssBytes: Math.max(...rss),
        samples: rss.length,
        sourceIds: inspected.sourceIds,
        engineVersion: artifact.receipt.runtime.engine.engineVersion,
        bytes: saved.length,
        output: hash(saved),
        receiptBytes: Buffer.byteLength(JSON.stringify(artifact.receipt)),
      })
    } finally {
      clearInterval(interval)
    }
  }
  assert.equal(imageLoads, 0)
  const tiff = await collectAssembly(await Promise.all(['Plate.idml', 'Links/plate.tif'].map(async relativePath =>
    ({ relativePath, file: new Blob([await readFile('image-input/' + relativePath)]) }))), { limits })
  const input = await tiff.documents[0].openInput()
  const doc = (await client.open(input).finally(input.release)).value
  try {
    const editorial = (await client.buildEditorial(doc, {})).value
    const mapped = (await client.applyMapping(editorial, mapping)).value
    const artifact = await projectDocument(client, mapped, { format: 'docx' }, port, tiff.documents[0].resourceHost,
      { budget, imageConversion: codec })
    assert.equal(imageLoads, 1)
    await writeFile('node-image.docx', artifact.bytes)
    image = artifact.receipt
  } finally {
    await client.release(doc)
    tiff.dispose()
  }
} finally {
  await codec.dispose()
  await port.dispose()
  await client.dispose()
}
await writeFile(
  out,
  JSON.stringify(
    {
      rows,
      image,
      imageLoads,
      startRss,
      hostRssAfterDispose: process.memoryUsage.rss(),
      node: process.version,
      platform: process.platform,
      idmlWasm: { bytes: idmlWasm.length, sha256: hash(idmlWasm) },
      input: hash(bytes),
      reference: hash(reference),
      mapping: hash(JSON.stringify(mapping)),
    },
    null,
    2,
  ) + '\n',
)
