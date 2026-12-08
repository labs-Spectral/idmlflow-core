import { expect, test } from 'vitest'
import { collectAssembly, createIdmlClient } from '../src/index.js'
import { installIdmlWorker } from '../src/worker/runtime.js'
import { bytes, TestWorker, wasm } from './fixtures/blocking-engine.js'
import { assemblyLimits as limits, file, zip, req } from './fixtures/assembly.js'

test('open_reads_idml_without_all_links', async () => {
  let readsOfTiff = 0
  class Counted extends Blob {
    override async arrayBuffer() { readsOfTiff++; return super.arrayBuffer() }
    override stream() { readsOfTiff++; return super.stream() }
    override slice(start?: number, end?: number) { readsOfTiff++; return super.slice(start, end) }
  }
  const source = await collectAssembly([file('Book/Main.IDML', bytes),
    { relativePath: 'Book/Links/photo.tif', file: new Counted(['unused TIFF']) }], { limits })
  const doc = source.documents[0]
  const client = createIdmlClient({ limits, workerFactory() {
    const worker = new TestWorker()
    installIdmlWorker(worker.workerScope, { wasmBytes: () => wasm })
    return worker
  } })
  try {
    const input = await doc.openInput()
    if (false) {
      // @ts-expect-error A collected assembly freezes its public manifest.
      source.manifest.sort()
      // @ts-expect-error Document manifests freeze their entries as well.
      doc.manifest[0].relativePath = 'changed'
    }
    const opened = await client.open({ ...input, manifest: Object.freeze(input.manifest) })
    expect((await client.inspect(opened.value, {})).value.sourceIds.length).toBeGreaterThan(0)
    expect(doc.manifest.map(entry => entry.relativePath)).toEqual(['Book/Links/photo.tif'])
    expect(readsOfTiff).toBe(0)
  } finally { await client.dispose(); source.dispose() }
})

test('central_directory_and_crc_are_checked', async () => {
  const archive = zip([['Book.idml', bytes], ['Links/note.txt', Uint8Array.of(1,2,3)]])
  const open = (raw: Uint8Array) => collectAssembly([file('Export.zip', raw)], { limits })
  await expect(open(archive.subarray(0, -12))).rejects.toMatchObject({ code: 'invalid_archive' })
  const source = await open(archive)
  expect((await source.documents[0].openInput()).bytes).toEqual(bytes)
  source.dispose()
  // Both copies of the checksum describe the same deliberately incorrect test value.
  const local = Buffer.from(archive).indexOf(Buffer.from('PK\x03\x04', 'binary'))
  const central = Buffer.from(archive).indexOf(Buffer.from('PK\x01\x02', 'binary'))
  archive[local + 14] ^= 1
  archive[central + 16] ^= 1
  const corrupt = await open(archive)
  await expect(corrupt.documents[0].openInput()).rejects.toMatchObject({ code: 'invalid_archive' })
  corrupt.dispose()
})

test('same_basename_stays_distinct and document roots are isolated', async () => {
  const archive = zip([['First/a.idml', bytes], ['Second/a.idml', bytes], ['First/Links/a/image.png', Uint8Array.of(1)],
    ['First/Links/b/image.png', Uint8Array.of(2)], ['Second/Links/a/image.png', Uint8Array.of(3)], ['Shared/common.gif', Uint8Array.of(4)]])
  const other = zip([['book.idml', bytes], ['Shared/common.gif', Uint8Array.of(5)]])
  const source = await collectAssembly([file('export.zip', archive),file('other.zip', other)], { limits })
  const [first, second, foreign] = source.documents
  expect(source.documents.map(doc => doc.relativePath)).toEqual(['First/a.idml', 'Second/a.idml','book.idml'])
  const [a,b] = first.manifest
  expect(a.resourceId).not.toBe(b.resourceId)
  expect(second.manifest).toEqual(first.manifest)
  expect(second.manifest.map(r => r.relativePath)).toContain('Shared/common.gif')
  const controller = new AbortController()
  const lease = await first.resourceHost.read(req(b.resourceId), controller.signal)
  expect(lease.status).toBe('ok')
  if (lease.status !== 'ok') throw Error('expected a resource')
  expect([...lease.bytes]).toEqual([2])
  lease.release()
  expect((await foreign.resourceHost.read(req(a.resourceId), controller.signal)).status).toBe('missing')
  source.dispose()
})

test('rejects unsafe names, collisions, nested ZIPs and invalid limits', async () => {
  for (const paths of [['../book.idml'], ['x:/book.idml'], ['a/book.idml', 'a/./book.idml'], ['a.idml','nested.zip']]) {
    const archive = zip(paths.map(path => [path, bytes]))
    await expect(collectAssembly([file('a.zip', archive)], { limits })).rejects.toBeDefined()
  }
  await expect(collectAssembly([file('book.idml', bytes)], { limits: { ...limits, maxEntries: 1.5 } })).rejects.toBeDefined()
})

test('refuses declared expansion before materialization; checks exact inflated length on read', async () => {
  const archive = zip([['book.idml', bytes], ['Links/large.tif', new Uint8Array(100000)]])
  expect(archive.byteLength).toBeLessThan(8192)
  await expect(collectAssembly([file('small.zip', archive)], { limits: { ...limits, maxExpandedBytes: 8192 } }))
    .rejects.toMatchObject({ code: 'limit_exceeded' })
  const wrong = zip([['book.idml', bytes]])
  const central = Buffer.from(wrong).indexOf(Buffer.from('PK\x01\x02', 'binary'))
  const view = new DataView(wrong.buffer)
  view.setUint32(22, bytes.length + 1, true)
  view.setUint32(central + 24, bytes.length + 1, true)
  const source = await collectAssembly([file('bad-size.zip', wrong)], { limits })
  await expect(source.documents[0].openInput()).rejects.toMatchObject({ code: 'invalid_archive' })
  source.dispose()
})

test('charges aggregate central directory metadata including unused entry comments', async () => {
  const archive = zip([['book.idml', bytes, 'x'.repeat(760)]])
  await expect(collectAssembly([file('a.zip', archive), file('b.zip', archive)], {
    limits: { ...limits, maxArtifactBytes: 1700 },
  })).rejects.toMatchObject({ code: 'limit_exceeded' })
})

test('charges EOCD archive comments across the selected ZIPs', async () => {
  const entries: [string, Uint8Array][] = [['book.idml', bytes], ['note.txt', Uint8Array.of(1)]]
  const noted = zip(entries, 'n'.repeat(900))
  const plain = zip(entries)
  const bounded = { limits: { ...limits, maxArtifactBytes: 3220 } }
  const single = await collectAssembly([file('one.zip', noted)], bounded)
  single.dispose()
  const mixed = await collectAssembly([file('one.zip', noted), file('two.zip', plain)], bounded)
  try { expect(mixed.documents).toHaveLength(2) } finally { mixed.dispose() }
  const both = collectAssembly([file('one.zip', noted), file('two.zip', noted)], bounded)
  await expect(both).rejects.toMatchObject({ code: 'limit_exceeded', message: 'Aggregate ZIP index metadata' })
})

test('the collection signal does not revoke a completed ZIP source', async () => {
  const controller = new AbortController()
  const archive = zip([['Book.idml', bytes]])
  const source = await collectAssembly([file('export.zip', archive)], { limits, signal: controller.signal })
  controller.abort()
  try { expect((await source.documents[0].openInput()).bytes).toEqual(bytes) }
  finally { source.dispose() }
})

test('public assembly manifest and host expose stable scoped identities for multiple selections', async () => {
  const archives = ['one.zip', 'two.zip'].map((path, i) => file(path,
    zip([['b.idml', bytes], ['Links/image.png', Uint8Array.of(i)]])))
  const source = await collectAssembly(archives, { limits })
  const reordered = await collectAssembly([...archives].reverse(), { limits })
  try {
    expect(new Set(source.documents.map(d => d.resourceId)).size).toBe(2)
    expect(source.manifest.map(r => r.relativePath)).toEqual(['one.zip/Links/image.png','two.zip/Links/image.png'])
    expect(source.manifest).toEqual(reordered.manifest)
    for (const [i, entry] of source.manifest.entries()) {
      expect(entry.resourceId).toMatch(/^[a-f0-9]{64}$/)
      const read = await source.resourceHost.read(req(entry.resourceId), new AbortController().signal)
      if (read.status !== 'ok') throw Error('expected a resource lease')
      try { expect([...read.bytes]).toEqual([i]) } finally { read.release() }
    }
  } finally { source.dispose(); reordered.dispose() }
})

test('simultaneous document reads share the assembly materialization budget', async () => {
  let resume!: () => void
  let reads = 0
  const paused = new Promise<void>(resolve => { resume = resolve })
  class Paused extends Blob {
    override async arrayBuffer() {
      reads++
      if (reads === 1) await paused
      return super.arrayBuffer()
    }
  }
  const source = await collectAssembly([{ relativePath: 'book.idml', file: new Paused([bytes]) }],
    { limits: { ...limits, maxExpandedBytes: bytes.length } })
  const job = source.documents[0].openInput()
  try {
    expect(source.ownedBytes).toBe(bytes.length)
    await expect(source.documents[0].openInput()).rejects.toMatchObject({ code: 'limit_exceeded' })
    expect(reads).toBe(1)
  } finally {
    resume()
    await job
    source.dispose()
  }
  expect(source.ownedBytes).toBe(0)
})

test('revoked pending reads stay charged against allocation until the Blob read settles', async () => {
  let resume!: () => void
  const paused = new Promise<void>(resolve => { resume = resolve })
  class Paused extends Blob {
    override async arrayBuffer() { await paused; return super.arrayBuffer() }
  }
  const source = await collectAssembly([{ relativePath: 'book.idml', file: new Paused([bytes]) }],
    { limits: { ...limits, maxExpandedBytes: bytes.length } })
  const abort = new AbortController()
  const job = source.documents[0].openInput(abort.signal)
  abort.abort()
  try {
    expect(source.ownedBytes).toBe(0)
    // Race a tick so a mistakenly admitted second read does not deadlock the fixture.
    const next = source.documents[0].openInput().then(() => 'ok', err => err.code)
    expect(await Promise.race([next,new Promise(resolve => setTimeout(() => resolve('blocked Blob'),5))])).toBe('limit_exceeded')
  } finally {
    resume()
    await expect(job).rejects.toMatchObject({ name: 'AbortError' })
    source.dispose()
  }
})
