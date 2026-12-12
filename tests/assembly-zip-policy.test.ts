import { createHash } from 'node:crypto'
import { expect, test } from 'vitest'
import { collectAssembly, createRuntimeBudget } from '../src/index.js'
import { zipIndex } from '../src/assembly/zip-index.js'
import { assemblyLimits as limits, file, png, req, zip } from './fixtures/assembly.js'
import { bytes } from './fixtures/blocking-engine.js'

const utf8 = (name: string) => Buffer.from(name, 'utf8')
const signal = new AbortController().signal
const collect = (archive: Uint8Array, bounds = limits) => collectAssembly([file('Selection.zip', archive)], { limits: bounds })

test('opens Finder UTF-8 documents and resource payloads while preserving authoritative names', async () => {
  const archive = zip([
    [{ raw: utf8('Été/Numéro.idml') }, bytes],
    [{ raw: utf8('Été/Links/élan.png') }, png],
    [{ raw: utf8('Été/Links/flèche.png'), efs: true, unicodePath: utf8('ignored.png') }, Uint8Array.of(2)],
    [{ raw: Buffer.from('caf\x82.png', 'latin1'), unicodePath: utf8('Été/Links/café.png') }, Uint8Array.of(3)],
  ])
  const source = await collect(archive)
  try {
    const [doc] = source.documents
    expect(doc.sourcePath).toBe('Été/Numéro.idml')
    const input = await doc.openInput()
    try {
      expect(input.documentPath).toBe('Été/Numéro.idml')
      expect(input.bytes).toEqual(bytes)
    } finally { input.release() }
    expect(source.manifest.map(row => row.relativePath)).toEqual(['Été/Links/café.png', 'Été/Links/flèche.png', 'Été/Links/élan.png'])
    const payloads = [Uint8Array.of(3), Uint8Array.of(2), png]
    for (const [i, row] of source.manifest.entries()) {
      const read = await doc.resourceHost.read(req(row.resourceId), signal)
      if (read.status !== 'ok') throw new Error('Expected the resource payload')
      try { expect(read.bytes).toEqual(payloads[i]) } finally { read.release() }
    }
    const correctedPath = 'Été/Links/élan.png'
    const formerPath = '├ët├⌐/Links/├⌐lan.png'
    const idFor = (path: string) => createHash('sha256').update(JSON.stringify(['Selection.zip', path])).digest('hex')
    expect(source.manifest[2].resourceId).toBe(idFor(correctedPath))
    for (const identifier of [idFor(formerPath), correctedPath]) {
      const read = await doc.resourceHost.read(req(identifier), signal)
      if (read.status === 'ok') read.release()
      expect(read.status).toBe('missing')
    }
  } finally { source.dispose() }
})

test('uses CP437 consistently throughout archives with a legacy unflagged filename', async () => {
  const source = await collect(zip([
    [{ raw: utf8('Café.idml') }, bytes],
    [{ raw: Buffer.from('Links/caf\x82.png', 'latin1') }, png],
    [{ raw: utf8('Links/épine.png') }, Uint8Array.of(1)],
    [{ raw: utf8('Links/été.png'), efs: true }, Uint8Array.of(2)],
  ]))
  try {
    expect(source.documents[0].relativePath).toBe('Caf├⌐.idml')
    expect(source.manifest.map(row => row.relativePath)).toEqual(['Links/café.png', 'Links/été.png', 'Links/├⌐pine.png'])
    const legacy = await source.resourceHost.read(req(source.manifest[0].resourceId), signal)
    if (legacy.status !== 'ok') throw new Error('Expected the CP437 resource payload')
    try { expect(legacy.bytes).toEqual(png) } finally { legacy.release() }
  } finally { source.dispose() }
})

test.each([{ unicodeCrcFlip: 1 }, { unicodeVersion: 2 }])('ignores unverified Unicode paths (%o)', async flags => {
  const source = await collect(zip([
    [{ raw: utf8('À lire.idml'), unicodePath: utf8('ignored.idml'), ...flags }, bytes],
  ]))
  try { expect(source.documents[0].relativePath).toBe('À lire.idml') }
  finally { source.dispose() }
})

test.each([
  { raw: Buffer.from('caf\x82.idml', 'latin1'), efs: true },
  { raw: utf8('fallback.idml'), unicodePath: Buffer.from('caf\x82.idml', 'latin1') },
])('refuses malformed authoritative UTF-8 (%o)', async name => {
  await expect(collect(zip([[name, bytes]]))).rejects.toMatchObject({ code: 'invalid_archive' })
})

test('detects collisions under the final normalized name', async () => {
  const archive = zip([
    [{ raw: utf8('Été/Numéro.idml') }, bytes],
    [{ raw: utf8('old-name.idml'), unicodePath: utf8('Été/./Numéro.idml') }, bytes],
  ])
  await expect(collect(archive)).rejects.toMatchObject({ code: 'ambiguous_path' })
})

test('ignores a collision that exists only in intermediate CP437 decoding', async () => {
  const source = await collect(zip([
    [{ raw: utf8('Café.idml') }, bytes],
    [{ raw: utf8('Caf├⌐.idml'), efs: true }, bytes],
  ]))
  try { expect(source.documents.map(doc => doc.relativePath)).toEqual(['Café.idml', 'Caf├⌐.idml']) }
  finally { source.dispose() }
})

// AppleDouble v2, one Finder Info entry (type 9) containing 32 bytes.
const appleDouble = Buffer.alloc(70)
appleDouble.writeUInt32BE(0x00051607, 0)
appleDouble.writeUInt32BE(0x00020000, 4)
appleDouble.writeUInt16BE(1, 24)
appleDouble.writeUInt32BE(9, 26)
appleDouble.writeUInt32BE(38, 30)
appleDouble.writeUInt32BE(32, 34)

test('reserves Finder sidecars without granting document or resource reads', async () => {
  const source = await collect(zip([
    ['Book.idml', bytes],
    ['__MACOSX/', Uint8Array.of()],
    ['__MACOSX/Été/._Sidecar.idml', appleDouble],
    ['__MACOSX/Été/._Sidecar.png', appleDouble],
    ['__MACOSX/ordinary.png', Uint8Array.of(1)],
    ['Été/._ordinary.png', png],
  ]))
  try {
    expect(source.documents.map(doc => doc.sourcePath)).toEqual(['Book.idml'])
    expect(source.manifest.map(row => row.relativePath)).toEqual(['__MACOSX/ordinary.png', 'Été/._ordinary.png'])
    const hiddenPath = '__MACOSX/Été/._Sidecar.png'
    const formerId = createHash('sha256').update(JSON.stringify(['Selection.zip', hiddenPath])).digest('hex')
    for (const host of [source.resourceHost, source.documents[0].resourceHost]) {
      for (const id of [formerId, hiddenPath]) {
        const read = await host.read(req(id), signal)
        if (read.status === 'ok') read.release()
        expect(read.status).toBe('missing')
      }
    }
    const read = await source.resourceHost.read(req(source.manifest[1].resourceId), signal)
    if (read.status !== 'ok') throw new Error('Expected the ordinary dot-underscore resource')
    try { expect(read.bytes).toEqual(png) } finally { read.release() }
  } finally { source.dispose() }
})

test('charges Finder sidecars against entry and declared expansion limits', async () => {
  const archive = zip([['Book.idml', bytes], ['__MACOSX/._Sidecar.zip', appleDouble]])
  const source = await collect(archive, { ...limits, maxEntries: 2, maxExpandedBytes: bytes.length + appleDouble.length })
  try { expect(source.resources).toHaveLength(0) }
  finally { source.dispose() }
  for (const bounds of [{ ...limits, maxEntries: 1 }, { ...limits, maxExpandedBytes: bytes.length + appleDouble.length - 1 }]) {
    await expect(collect(archive, bounds)).rejects.toMatchObject({ code: 'limit_exceeded' })
  }
})

test.each([
  ['__MACOSX/./._Sidecar.png', '__MACOSX/._Sidecar.png'],
  ['__MACOSX/._Sidecar.png/image.png', '__MACOSX/._Sidecar.png'],
])('reserves the normalized namespace occupied by Finder sidecars (%s)', async (first, second) => {
  const archive = zip([['Book.idml', bytes], [first, appleDouble], [second, appleDouble]])
  await expect(collect(archive)).rejects.toMatchObject({ code: 'ambiguous_path' })
})

test.each([
  '__MACOSX/Folder/../._Sidecar.png',
  '__MACOSX/Folder/._Sidecar.png\u0000',
])('validates the path of Finder-shaped rows (%j)', async path => {
  const archive = zip([['Book.idml', bytes], [{ raw: utf8(path) }, appleDouble]])
  await expect(collect(archive)).rejects.toMatchObject({ code: 'invalid_path' })
})

test.each(['Links/symlink.png', '__MACOSX/._symlink.png'])('rejects ZIP symlinks before granting any reads (%s)', async path => {
  const archive = zip([['Book.idml', bytes], [{ raw: utf8(path), mode: 0o120777 }, utf8('../../outside.png')]])
  const accounting = createRuntimeBudget(1_000_000)
  await expect(collectAssembly([file('Selection.zip', archive)], { limits, accounting }))
    .rejects.toMatchObject({ code: 'invalid_archive' })
  expect(accounting.ownedBytes).toBe(0)
})

test.each([
  ['FIFO', 0o010644],
  ['character device', 0o020600],
  ['block device', 0o060600],
  ['socket', 0o140644],
] as const)('refuses a ZIP %s as an assembly resource', async (type, mode) => {
  const archive = zip([['Book.idml', bytes], [{ raw: utf8(type), mode }, Uint8Array.of()]])
  await expect(collect(archive)).rejects.toMatchObject({ code: 'invalid_archive' })
})

test('rejects a Finder-shaped FIFO before yielding any inventory row', async () => {
  const archive = zip([
    ['Book.idml', bytes],
    [{ raw: utf8('__MACOSX/._Queue'), mode: 0o010000 }, Uint8Array.of()],
  ])
  const inventory = zipIndex(file('unused.zip', archive).file, limits, limits.maxArtifactBytes, () => {},
    signal, undefined, { mode: 'assembly', maxEntries: limits.maxEntries })
  try { await expect(inventory.next()).rejects.toMatchObject({ code: 'invalid_archive' }) }
  finally { await inventory.return(undefined) }
})

test('checks central and local raw filenames when a decoded resource is read', async () => {
  const archive = zip([[{ raw: utf8('Élan.png') }, png], ['Book.idml', bytes]])
  // Replace one continuation byte in the first local header with another valid UTF-8 continuation byte.
  archive[31] = 0x8a
  const source = await collect(archive)
  try {
    expect(source.manifest[0].relativePath).toBe('Élan.png')
    await expect(source.resourceHost.read(req(source.manifest[0].resourceId), signal)).rejects.toMatchObject({ code: 'invalid_archive' })
  } finally { source.dispose() }
})

test('keeps the default ZIP index filename and special-file behavior for Office callers', async () => {
  const archive = zip([
    [{ raw: utf8('Café.png') }, png],
    [{ raw: utf8('another.png'), mode: 0o120777 }, utf8('Café.png')],
    [{ raw: utf8('Queue'), mode: 0o010644 }, Uint8Array.of()],
  ])
  const sources: string[] = []
  for await (const row of zipIndex(file('unused.zip', archive).file, limits, limits.maxArtifactBytes, () => {})) {
    sources.push(row.sourcePath)
  }
  expect(sources).toEqual(['Caf├⌐.png', 'another.png', 'Queue'])
})

test('shares normalized encoding and sidecar metadata without exposing a sidecar reader', async () => {
  const archive = zip([
    [{ raw: utf8('Été'), mode: 0o040755 }, Uint8Array.of()],
    [{ raw: utf8('Été/./Numéro.idml'), mode: 0o100644 }, bytes],
    [{ raw: utf8('__MACOSX/Été/._Numéro.idml'), mode: 0o100644 }, appleDouble],
  ])
  const rows = []
  for await (const row of zipIndex(file('unused.zip', archive).file, limits, limits.maxArtifactBytes, () => {},
    signal, undefined, { mode: 'assembly', maxEntries: limits.maxEntries })) {
    rows.push(row)
  }
  expect(rows).toMatchObject([
    { sourcePath: 'Été', relativePath: 'Été', directory: true, size: 0, appleDouble: false, encoding: 'utf-8' },
    { sourcePath: 'Été/./Numéro.idml', relativePath: 'Été/Numéro.idml', directory: false, size: bytes.length, appleDouble: false, encoding: 'utf-8' },
    { sourcePath: '__MACOSX/Été/._Numéro.idml', relativePath: '__MACOSX/Été/._Numéro.idml', directory: false, size: appleDouble.length, appleDouble: true, encoding: 'utf-8' },
  ])
  expect(rows[2]).not.toHaveProperty('file')
})
