import { createHash, randomUUID } from 'node:crypto'
import { readFile, writeFile, mkdir, link, unlink, stat } from 'node:fs/promises'
import { dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Uint8ArrayReader, Uint8ArrayWriter, ZipReader } from '@zip.js/zip.js'
import manifest from '../src/pandoc/asset-manifest.json' with { type: 'json' }

const args = process.argv.slice(2)
let output = fileURLToPath(new URL('../assets/pandoc/pandoc.wasm', import.meta.url))
let archive
while (args.length) {
  const option = args.shift(), path = args.shift()
  if (!path || !['--output', '--archive'].includes(option)) throw new Error('Usage: download-pandoc [--output path] [--archive path]')
  if (option === '--output') output = path
  else archive = path
}
function verify(bytes, pin) {
  if (bytes.length !== pin.bytes || createHash('sha256').update(bytes).digest('hex') !== pin.sha256) {
    throw new Error('Pandoc SHA-256 or length differs from the pinned manifest')
  }
  return bytes
}
async function readVerified(path, pin) {
  if ((await stat(path)).size !== pin.bytes) throw new Error('Pandoc SHA-256 or length differs from the pinned manifest')
  return verify(await readFile(path), pin)
}
async function download() {
  const response = await fetch(manifest.archive.url)
  if (!response.ok || !response.body) throw new Error('Pandoc archive download failed: ' + response.status)
  const buffer = new Uint8Array(manifest.archive.bytes)
  let offset = 0
  for await (const chunk of response.body) {
    if (chunk.length > buffer.length - offset) throw new Error('Pandoc archive exceeds pinned length')
    buffer.set(chunk, offset)
    offset += chunk.length
  }
  return verify(buffer.subarray(0, offset), manifest.archive)
}
async function acquire() {
  try {
    await readVerified(output, manifest.wasm)
    return
  } catch (error) { if (error.code !== 'ENOENT') throw error }
  const compressed = archive ? await readVerified(archive, manifest.archive) : await download()
  const zip = new ZipReader(new Uint8ArrayReader(compressed), { useWebWorkers: false })
  let bytes
  try {
    const entries = await zip.getEntries()
    const entry = entries[0]
    if (entries.length !== 1 || entry.directory || entry.filename !== manifest.wasm.filename ||
        entry.uncompressedSize !== manifest.wasm.bytes) throw new Error('Unexpected Pandoc archive member')
    bytes = verify(await entry.getData(new Uint8ArrayWriter(), { checkSignature: true }), manifest.wasm)
  } finally { await zip.close() }
  await mkdir(dirname(output), { recursive: true })
  const temp = output + '.' + randomUUID() + '.tmp'
  await writeFile(temp, bytes, { flag: 'wx' })
  try {
    try { await link(temp, output) } catch (error) { if (error.code !== 'EEXIST') throw error }
    await readVerified(output, manifest.wasm)
  } finally { await unlink(temp) }
}
await acquire()
console.log('Verified Pandoc ' + manifest.runtimeVersion + ' SHA-256 ' + manifest.wasm.sha256)
