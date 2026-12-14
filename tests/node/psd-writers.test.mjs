import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import test from 'node:test'
import { Uint8ArrayReader, Uint8ArrayWriter, ZipReader } from '@zip.js/zip.js'
import {
  checkComposition,
  collectAssembly,
  composeDocument,
  createIdmlClient,
  projectDocument,
  runtimeProfiles,
} from '@spectral_labs/idmlflow'
import {
  createNodeIdmlWorkerFactory,
  createNodeImageConversionPort,
  createNodePandocAstPort,
} from '@spectral_labs/idmlflow/node'
import { png } from './fixtures/png.mjs'

const { engine: limits, pandoc: budget, timeoutMs } = runtimeProfiles.cli
const mapping = { rules: [] }
const psdRecipe = 'psd-to-png-v1'
const tiffRecipe = 'tiff-to-png-v1'
const combinedPolicy = 'tiff-and-psd-to-png-v1'
const overrideCode = 'psd_layer_visibility_override'
const formats = ['docx', 'odt', 'markdown']
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const readFixture = name => readFile(new URL('../fixtures/psd/' + name, import.meta.url))
const asset = () => readFile(process.env.IDMLFLOW_IMAGE_WASM ?? resolve('assets/images/magick.wasm'))
const markdownOptions = format => format === 'markdown' ? { markdownMediaDirectory: 'media' } : {}

async function specimens() {
  const [
    primary, alternate, placement, mixed, tiff, directPng, jpeg, oracleJson,
  ] = await Promise.all([
    readFixture('Links/authored.psd'),
    readFixture('alternate/Links/authored.psd'),
    readFixture('photoshop-placement.idml'),
    readFixture('mixed-media.idml'),
    readFixture('../images/rgba.tif'),
    readFixture('Links/native.png'),
    readFixture('Links/native.jpg'),
    readFixture('pixels.json'),
  ])
  const oracle = JSON.parse(oracleJson)
  const expectedPixels = new Map([
    [sha256(primary), Buffer.from(oracle.oracles.composite.rgbaBase64, 'base64')],
    [sha256(alternate), Buffer.from(oracle.oracles.alternate.rgbaBase64, 'base64')],
  ])
  return { primary, alternate, placement, mixed, tiff, directPng, jpeg, oracle, expectedPixels }
}

function packageFiles(document, psd, prefix = '', other = []) {
  return [
    { relativePath: prefix + 'Book.idml', file: new Blob([document]) },
    { relativePath: prefix + 'Links/authored.psd', file: new Blob([psd]) },
    ...other.map(([name, bytes]) => ({ relativePath: prefix + 'Links/' + name, file: new Blob([bytes]) })),
  ]
}

function createPorts(t) {
  const client = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
  const writer = createNodePandocAstPort({ pandocWasmPath: resolve('assets/pandoc/pandoc.wasm'), budget, timeoutMs })
  const codec = createNodeImageConversionPort({ loadWasm: asset })
  const calls = []
  const imageConversion = {
    ...codec,
    async convert(request, ...args) {
      calls.push([request.recipe, request.sourceSha256])
      return codec.convert(request, ...args)
    },
  }
  t.after(async () => {
    await Promise.all([writer.dispose(), client.dispose(), codec.dispose()])
  })
  return { client, writer, imageConversion, calls }
}

async function single(ports, files, format, imagePolicy = psdRecipe) {
  const { client, writer, imageConversion } = ports
  const assembly = await collectAssembly(files, { limits })
  const document = assembly.documents[0]
  let opened
  try {
    const input = await document.openInput()
    try { opened = (await client.open(input)).value }
    finally { input.release() }
    const editorial = (await client.buildEditorial(opened, {})).value
    const mapped = (await client.applyMapping(editorial, mapping)).value
    return await projectDocument(client, mapped, { format, imageConversion: imagePolicy }, writer,
      document.resourceHost, { budget, imageConversion, ...markdownOptions(format) })
  } finally {
    if (opened) await client.release(opened)
    assembly.dispose()
    await assembly.whenReadsSettled()
  }
}

function assertPsdPixels(bytes, source, data) {
  const { w, h, pixels } = png(bytes)
  assert.deepEqual([w, h], [data.oracle.width, data.oracle.height])
  const expected = data.expectedPixels.get(source)
  assert.ok(expected, source)
  assert.equal(pixels.length, expected.length)
  for (let at = 0; at < expected.length; at += 4) {
    const alpha = expected[at + 3]
    assert.equal(pixels[at + 3], alpha, 'alpha of pixel ' + at / 4)
    if (!alpha) continue
    // The pinned decoder unassociates the PSD's merged samples, which may
    // round one unit differently from Photoshop at intermediate alpha.
    const tolerance = alpha === 255 ? 0 : 1
    for (let channel = 0; channel < 3; channel++) {
      assert.ok(Math.abs(pixels[at + channel] - expected[at + channel]) <= tolerance,
        'RGB channel ' + channel + ' of pixel ' + at / 4)
    }
  }
}

async function unpackOfficeMedia(archive, locations) {
  const zip = new ZipReader(new Uint8ArrayReader(archive), { useWebWorkers: false })
  try {
    const contents = {}
    const names = new Set(locations)
    for (const entry of await zip.getEntries()) {
      if (names.has(entry.filename)) contents[entry.filename] = await entry.getData(new Uint8ArrayWriter())
    }
    return contents
  } finally { await zip.close() }
}

async function assertDelivery(artifact, media, data, verifyImage) {
  const markdown = artifact.format === 'markdown'
  const locations = markdown
    ? [...new TextDecoder().decode(artifact.bytes).matchAll(/!\[[^\]]*\]\((media\/[^ )]+)(?: [^)]*)?\)/g)]
      .map(match => match[1])
    : JSON.parse(execFileSync('python3', ['tests/fixtures/writers/inspect-repeated.py', artifact.format],
      { input: artifact.bytes })).drawingPaths
  assert.equal(locations.length, media.length)
  if (markdown) assert.deepEqual(locations, media.map(asset => asset.location))
  const contents = markdown ? artifact.files : await unpackOfficeMedia(artifact.bytes, locations)
  assert.ok(media.every(row => row.disposition === (markdown ? 'linked' : 'embedded')))
  assert.deepEqual(artifact.receipt.artifact, { sha256: sha256(artifact.bytes), byteLength: artifact.bytes.length })
  if (markdown) {
    assert.deepEqual(Object.keys(contents).sort(), [...new Set(locations)].sort())
    if (artifact.receipt.kind === 'composition') {
      assert.deepEqual(Object.entries(artifact.receipt.files).sort(), Object.entries(contents).sort()
        .map(([name, bytes]) => [name, { sha256: sha256(bytes), byteLength: bytes.length }]))
    }
  } else assert.deepEqual(Object.keys(artifact.files), [])

  const pathsByDigest = new Map()
  for (const [index, row] of media.entries()) {
    const path = locations[index]
    const paths = pathsByDigest.get(row.sha256) ?? new Set()
    paths.add(path)
    pathsByDigest.set(row.sha256, paths)
    const bytes = contents[path]
    assert.ok(bytes, path)
    assert.equal(sha256(bytes), row.sha256)
    assert.equal(bytes.length, row.byteLength)
    if (row.derivation && verifyImage) {
      assert.equal(row.mediaType, 'image/png')
      verifyImage(bytes, row.derivation)
    } else if (row.derivation?.recipe === psdRecipe) {
      assert.equal(row.mediaType, 'image/png')
      assertPsdPixels(bytes, row.derivation.sourceSha256, data)
    } else if (row.derivation?.recipe === tiffRecipe) {
      assert.equal(row.mediaType, 'image/png')
      assert.equal(row.derivation.sourceSha256, sha256(data.tiff))
      assert.deepEqual(png(bytes).pixels, [
        255, 0, 10, 255, 0, 255, 20, 64, 0, 30, 255, 128,
        101, 102, 103, 230, 37, 19, 93, 123, 219, 39, 25, 33,
      ])
    } else if (row.mediaType === 'image/png') {
      assert.equal(row.sha256, sha256(data.directPng))
    } else {
      assert.equal(row.mediaType, 'image/jpeg')
      assert.equal(row.sha256, sha256(data.jpeg))
    }
  }
  for (const row of media) {
    const reported = row.locations ?? artifact.receipt.assets[row.assetKey].locations
    const expected = markdown ? new Set([row.location]) : pathsByDigest.get(row.sha256)
    assert.deepEqual(new Set(reported), expected)
    assert.equal(row.location, expected.size === 1 ? [...expected][0] : null)
  }
}

test('Photoshop PSD placements survive single and separate projections through the real writers', async t => {
  const ports = createPorts(t)
  const data = await specimens()
  const files = packageFiles(data.placement, data.primary)
  for (const format of formats) await t.test(format, async () => {
    ports.calls.length = 0
    const result = await single(ports, files, format)
    assert.equal(result.receipt.media.length, 2)
    const overrides = result.diagnostics.filter(issue => issue.code === overrideCode)
    const source = result.receipt.media[1].source
    assert.deepEqual(overrides.map(issue => [issue.part, issue.locator]), [[source.part, source.locator]])
    assert.deepEqual(ports.calls, [[psdRecipe, sha256(data.primary)]])
    await assertDelivery(result, result.receipt.media, data)
  })
  const alternate = await single(ports, packageFiles(data.placement, data.alternate), 'markdown')
  assert.equal(alternate.receipt.media.length, 2)
  assert.ok(alternate.receipt.media.every(row => row.derivation.sourceSha256 === sha256(data.alternate)))
  await assertDelivery(alternate, alternate.receipt.media, data)
})

test('real composed writers preserve distinct PSDs and a mixed TIFF, PNG and JPEG chapter', async t => {
  const { client, writer, imageConversion, calls } = createPorts(t)
  const data = await specimens()
  const primary = packageFiles(data.placement, data.primary, 'one/')
  const mixed = packageFiles(data.mixed, data.primary, 'two/', [
    ['native.tif', data.tiff], ['native.png', data.directPng], ['native.jpg', data.jpeg],
  ])
  const alternate = packageFiles(data.placement, data.alternate, 'three/')
  const occurrences = [[primary, 'primary'], [mixed, 'mixed'], [alternate, 'alternate']]
    .map(([files, id]) => ({ id, mapping, source: { files }, scope: 'chapter' }))
  const expectedCalls = [
    [psdRecipe, sha256(data.primary)], [tiffRecipe, sha256(data.tiff)], [psdRecipe, sha256(data.alternate)],
  ]
  const options = { budget, imageConversion }

  for (const format of formats) await t.test(format, async () => {
    const request = {
      occurrences, order: { source: 'manual', modifiedByUser: false }, referencePolicy: 'keep-text',
      target: { format, imageConversion: combinedPolicy, ...markdownOptions(format) },
    }
    calls.length = 0
    const ready = await checkComposition(client, request, writer, options)
    assert.equal(ready.exportable, true, JSON.stringify(ready.issues))
    assert.deepEqual(calls, expectedCalls)
    assert.equal(ready.counts.byCode[overrideCode], 3)
    calls.length = 0
    const output = await composeDocument(client, request, writer, { ...options, expectedBinding: ready.binding })
    assert.deepEqual(calls, expectedCalls)
    assert.deepEqual(output.receipt.issues, ready.issues)
    assert.equal(output.receipt.preparation.imageRecipe, combinedPolicy)
    const rows = output.receipt.occurrences.map(chapter => chapter.media)
    assert.deepEqual(rows.map(placements => placements.length), [2, 5, 2])
    assert.ok(rows.flat().every(row => row.assetKey))
    assert.equal(rows[0][0].assetKey, rows[1][0].assetKey)
    assert.notEqual(rows[0][0].assetKey, rows[2][0].assetKey)
    assert.equal(Object.keys(output.receipt.assets).length, 5)
    await assertDelivery(output, rows.flat(), data)
    if (format === 'markdown') {
      const tiffOnly = { ...request, target: { ...request.target, imageConversion: tiffRecipe } }
      const legacy = await checkComposition(client, tiffOnly, writer, options)
      assert.equal(legacy.exportable, true, JSON.stringify(legacy.issues))
      assert.notEqual(legacy.binding, ready.binding)
      await assert.rejects(composeDocument(client, tiffOnly, writer, { ...options, expectedBinding: ready.binding }),
        error => error.diagnostic?.code === 'composition-binding-mismatch')
    }
  })
})

test('unusable Photoshop composites produce diagnostic placeholders and aborts stop the active check', async t => {
  const { client, writer, imageConversion } = createPorts(t)
  const data = await specimens()
  const unmerged = Buffer.from(data.primary)
  const versionResource = unmerged.indexOf(Buffer.from([0x38, 0x42, 0x49, 0x4d, 0x04, 0x21]))
  assert.ok(versionResource > 26)
  const nameLength = unmerged[versionResource + 6] + 1
  const mergedMarker = versionResource + 6 + nameLength + nameLength % 2 + 8
  assert.equal(unmerged[mergedMarker], 1)
  // Leave all layers and image bytes intact. Marking the merged image absent
  // must still forbid the compatible decoder from reconstructing a replacement.
  unmerged[mergedMarker] = 0
  const invalid = Buffer.from(data.primary)
  invalid[0] = 0
  let compositeOffset = 26
  for (let section = 0; section < 3; section++)
    compositeOffset += 4 + data.primary.readUInt32BE(compositeOffset)
  // The PSD is structurally admitted as ZIP-compressed. The deliberately
  // corrupt zlib stream must be refused by the actual image Worker.
  const unreadable = Buffer.concat([
    data.primary.subarray(0, compositeOffset), Buffer.from([0, 2, 0x78, 0x9c, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
  ])
  const limitedCodec = createNodeImageConversionPort({ loadWasm: asset, limits: { maxPsdLayers: 1 } })
  t.after(() => limitedCodec.dispose())

  const request = bytes => ({
    occurrences: [{ id: 'chapter', mapping, source: { files: packageFiles(data.placement, bytes) } }],
    order: { source: 'manual', modifiedByUser: false }, referencePolicy: 'keep-text',
    target: { format: 'markdown', imageConversion: psdRecipe, markdownMediaDirectory: 'media' },
  })
  for (const [code, bytes, converter, placeholder] of [
    ['psd_composite_missing', unmerged, imageConversion, 'nonEmbeddable'],
    ['psd_invalid_data', invalid, imageConversion, 'invalidData'],
    ['psd_composite_unreadable', unreadable, imageConversion, 'invalidData'],
    ['psd_limit_exceeded', data.primary, limitedCodec, 'budget'],
  ]) await t.test(code, async () => {
    const input = request(bytes)
    const options = { budget, imageConversion: converter }
    const ready = await checkComposition(client, input, writer, options)
    assert.equal(ready.exportable, true, JSON.stringify(ready.issues))
    assert.ok(ready.issues.some(item => item.kind === 'warning' && item.diagnostic.code === code))
    const result = await composeDocument(client, input, writer, { ...options, expectedBinding: ready.binding })
    assert.deepEqual(result.receipt.issues, ready.issues)
    assert.deepEqual(Object.keys(result.files), [])
    assert.equal(result.receipt.occurrences[0].media.length, 2)
    assert.ok(result.receipt.occurrences[0].media.every(row =>
      row.disposition === 'placeholder' && row.placeholder === placeholder && row.assetKey === null))
  })

  const started = Promise.withResolvers()
  const controller = new AbortController()
  const blockedCodec = createNodeImageConversionPort({
    loadWasm(signal) {
      started.resolve(signal)
      return new Promise((_, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason), { once: true })
      })
    },
  })
  t.after(() => blockedCodec.dispose())
  const work = checkComposition(client, request(data.primary), writer,
    { budget, imageConversion: blockedCodec, signal: controller.signal })
  const cancelled = assert.rejects(work, { name: 'AbortError' })
  const loadingSignal = await Promise.race([started.promise, work])
  controller.abort()
  await cancelled
  assert.equal(loadingSignal.aborted, true)
})

const colorFixture = name => readFile(new URL('../fixtures/color-modes/' + name, import.meta.url))

function matchesSamples(output, witness, partialAlphaTolerance = 0) {
  assert.deepEqual([output.w, output.h, output.pixels.length], [witness.width, witness.height, witness.rgba.length])
  for (let i = 0; i < witness.rgba.length; i += 4) {
    const alpha = witness.rgba[i + 3]
    assert.equal(output.pixels[i + 3], alpha, 'alpha at pixel ' + i / 4)
    if (!alpha) continue
    const tolerance = alpha === 255 ? 0 : partialAlphaTolerance
    for (let channel = 0; channel < 3; channel++)
      assert.ok(Math.abs(output.pixels[i + channel] - witness.rgba[i + channel]) <= tolerance,
        'color at pixel ' + i / 4 + ', channel ' + channel)
  }
}

async function colorFiles(load, entries) {
  return Promise.all(entries.map(async ([relativePath, source = relativePath]) =>
    ({ relativePath, file: new Blob([await load(source)]) })))
}

async function colorOracle(name, width, height) {
  return { width, height, rgba: await colorFixture('references/' + name + '.rgba') }
}

test('Photoshop gray and Bitmap pixels survive single, separate and grouped chapter writers', async t => {
  const ports = createPorts(t)
  const { client, writer, imageConversion, calls } = ports
  const [first, second, gray, alternate, bitmap, directPng, jpeg] = await Promise.all([
    colorFiles(colorFixture, [
      ['chapter-01.idml'], ['Links/gray-layered.psd'], ['Links/gray-layered-original-icc.psd'],
      ['Links/bitmap-width13.psd'], ['Links/bitmap-min-is-black.tif'], ['Links/bitmap-photoshop.tif'],
      ['Links/native.png'], ['Links/duotone-two-inks.psd'],
    ]),
    colorFiles(colorFixture, [
      ['alternate/chapter-02.idml'], ['alternate/Links/gray-layered.psd'], ['alternate/Links/bitmap-width13.psd'],
      ['alternate/Links/native.jpg'], ['alternate/Links/cmyk-untagged.psd'],
    ]),
    colorOracle('gray', 19, 7), colorOracle('alternate-gray', 19, 7), colorOracle('bitmap', 13, 5),
    colorFixture('Links/native.png'), colorFixture('alternate/Links/native.jpg'),
  ])
  const witnesses = new Map()
  const files = [[first[1], gray], [first[2], gray], [first[3], bitmap], [first[4], bitmap], [first[5], bitmap], [second[1], alternate]]
  for (const [asset, expected] of files)
    witnesses.set(sha256(Buffer.from(await asset.file.arrayBuffer())), expected)
  const iccPsd = Buffer.from(await first[2].file.arrayBuffer())
  const iccHash = sha256(iccPsd)
  const originalProfileHash = '0e01b050423116844098c255399f03d809270288c062529dcb40f98dd447daa1'
  const verifyImage = (bytes, derivation) => {
    const output = png(bytes)
    const expected = witnesses.get(derivation.sourceSha256)
    assert.ok(expected, derivation.sourceSha256)
    assert.equal(derivation.colorTransform, undefined)
    matchesSamples(output, expected, 1)
    if (derivation.sourceSha256 === iccHash) assert.equal(sha256(output.icc), originalProfileHash)
    else assert.equal(output.icc, undefined)
  }
  const data = { directPng, jpeg }
  const occurrences = [[first, 'gray-and-bitmap'], [second, 'alternate-gray']]
    .map(([files, id]) => ({ id, mapping, source: { files }, scope: 'chapter' }))
  const options = { budget, imageConversion }
  const embedded = rows => rows.filter(row => row.disposition !== 'placeholder')
  for (const format of formats) await t.test(format, async () => {
    for (const [input, refusals] of [[first, ['psd_unsupported_mode']], [second, ['psd_icc_profile_required']]]) {
      const output = await single(ports, input, format, combinedPolicy)
      assert.equal(output.receipt.media.filter(row => row.disposition === 'placeholder').length, refusals.length)
      for (const code of refusals) assert.ok(output.diagnostics.some(diagnostic => diagnostic.code === code))
      await assertDelivery(output, embedded(output.receipt.media), data, verifyImage)
    }
    const request = {
      occurrences, order: { source: 'manual', modifiedByUser: false }, referencePolicy: 'keep-text',
      target: { format, imageConversion: combinedPolicy, ...markdownOptions(format) },
    }
    calls.length = 0
    const ready = await checkComposition(client, request, writer, options)
    assert.equal(ready.exportable, true, JSON.stringify(ready.issues))
    assert.equal(calls.length, 6)
    assert.equal(new Set(calls.map(([, digest]) => digest)).size, 6)
    calls.length = 0
    const output = await composeDocument(client, request, writer, { ...options, expectedBinding: ready.binding })
    assert.equal(calls.length, 6)
    assert.deepEqual(output.receipt.issues, ready.issues)
    assert.deepEqual(output.receipt.occurrences.map(chapter => chapter.id), occurrences.map(chapter => chapter.id))
    const [a, b] = output.receipt.occurrences.map(chapter => chapter.media)
    assert.deepEqual([a.length, b.length], [7, 4])
    assert.equal(a[2].assetKey, b[1].assetKey, 'reuse of the Bitmap across chapters')
    assert.notEqual(a[0].assetKey, b[0].assetKey, 'same PSD basename, different composite')
    for (const [refused, code] of [[a[6], 'psd_unsupported_mode'], [b[3], 'psd_icc_profile_required']]) {
      assert.equal(refused.disposition, 'placeholder')
      assert.equal(refused.assetKey, null)
      const issue = output.receipt.issues.find(item => item.kind === 'warning' && item.diagnostic.code === code)
      assert.ok(issue, code)
      assert.equal(issue.diagnostic.part, refused.source.part)
      assert.deepEqual(issue.diagnostic.locator, refused.source.locator)
    }
    await assertDelivery(output, embedded([...a, ...b]), data, verifyImage)
  })
})

// The optional local Photoshop originals contain Adobe ICC data. They are kept outside Git.
if (process.env.IDMLFLOW_PRIVATE_COLOR_FIXTURES) {
  test('private Photoshop CMYK and gray ICC originals match all three writer deliveries', async t => {
    const ports = createPorts(t)
    const root = process.env.IDMLFLOW_PRIVATE_COLOR_FIXTURES
    const load = name => readFile(resolve(root, name))
    const [files, gray, cmyk] = await Promise.all([
      colorFiles(load, [
        ['color-icc-proof.idml'], ['gray-layered-icc.psd'], ['gray-layered-icc.tif'],
        ['cmyk-icc.psd'], ['cmyk-icc.tif'],
      ]),
      colorOracle('gray', 19, 7),
      colorOracle('cmyk-srgb', 20, 12),
    ])
    const sourceProfiles = new Map()
    for (const [file, expected] of [[files[1], gray], [files[2], gray], [files[3], cmyk], [files[4], cmyk]])
      sourceProfiles.set(sha256(Buffer.from(await file.file.arrayBuffer())), expected)
    const srgbHash = '6f6fe5cc53cd24ceeb7997fb24ce2889fdfb88d88ce4fdc5f8e25e0481294953'
    const lab = rgb => {
      const [r, g, b] = rgb.map(value => {
        const sample = value / 255
        return sample <= 0.04045 ? sample / 12.92 : ((sample + 0.055) / 1.055) ** 2.4
      })
      const [x, y, z] = [
        (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047,
        0.2126729 * r + 0.7151522 * g + 0.0721750 * b,
        (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883,
      ].map(value => value > (6 / 29) ** 3 ? Math.cbrt(value) : value / (3 * (6 / 29) ** 2) + 4 / 29)
      return [116 * y - 16, 500 * (x - y), 200 * (y - z)]
    }
    const verifyImage = (bytes, derivation) => {
      const expected = sourceProfiles.get(derivation.sourceSha256)
      assert.ok(expected)
      const output = png(bytes)
      if (expected === gray) {
        assert.equal(derivation.colorTransform, undefined)
        assert.equal(output.icc.toString('ascii', 16, 20), 'GRAY')
        matchesSamples(output, expected, 1)
        return
      }
      assert.equal(derivation.colorTransform, 'cmyk-to-srgb-v1')
      assert.equal(sha256(output.icc), srgbHash)
      assert.deepEqual([output.w, output.h], [expected.width, expected.height])
      for (let i = 0; i < expected.rgba.length; i += 4) {
        assert.equal(output.pixels[i + 3], 255)
        const a = lab(output.pixels.slice(i, i + 3))
        const b = lab(Array.from(expected.rgba.subarray(i, i + 3)))
        const deltaE = Math.hypot(...a.map((value, component) => value - b[component]))
        assert.ok(deltaE <= 1, 'CIE76 difference at pixel ' + i / 4 + ': ' + deltaE)
      }
    }
    for (const format of formats) await t.test(format, async () => {
      const result = await single(ports, files, format, combinedPolicy)
      assert.equal(result.receipt.media.length, 4)
      await assertDelivery(result, result.receipt.media, {}, verifyImage)
    })
    const figure = process.env.IDMLFLOW_PRIVATE_FIGURE_PSD
    const figureTiff = process.env.IDMLFLOW_PRIVATE_FIGURE_TIFF
    if (figure && figureTiff) {
      const figureFiles = files.slice()
      for (const [index, path] of [[1, figure], [2, figureTiff]])
        figureFiles[index] = { ...files[index], file: new Blob([await readFile(path)]) }
      const figureWitnesses = new Set()
      for (const file of figureFiles.slice(1, 3)) figureWitnesses.add(sha256(Buffer.from(await file.file.arrayBuffer())))
      for (const format of formats) await t.test('Figure 1.1 ' + format, async () => {
        const result = await single(ports, figureFiles, format, combinedPolicy)
        assert.equal(result.receipt.media.length, 4)
        await assertDelivery(result, result.receipt.media, {}, (bytes, derivation) => {
          if (!figureWitnesses.has(derivation.sourceSha256)) return verifyImage(bytes, derivation)
          const output = png(bytes)
          assert.deepEqual([output.w, output.h], [1300, 789])
          assert.equal(output.icc.toString('ascii', 16, 20), 'GRAY')
          const samples = Buffer.alloc(output.w * output.h)
          for (let pixel = 0; pixel < samples.length; pixel++) {
            const [gray, green, blue, alpha] = output.pixels.slice(4 * pixel, 4 * pixel + 4)
            assert.equal(gray, green)
            assert.equal(gray, blue)
            assert.equal(alpha, 255)
            samples[pixel] = gray
          }
          assert.equal(sha256(samples), 'f274e2b87a65bbf898e0f64d9f5c505b68447918aa97ee00926dd28eebbdbf77')
        })
      })
    }
  })
}
