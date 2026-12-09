import { constants } from 'node:fs'
import { createHash, randomUUID } from 'node:crypto'
import { link, mkdir, open, unlink } from 'node:fs/promises'
import { dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gunzipSync } from 'node:zlib'
import manifest from '../src/images/asset-manifest.json' with { type: 'json' }

const args = process.argv.slice(2)
const options = new Map()
while (args.length) {
  const option = args.shift(), path = args.shift()
  if (!path || !['--output', '--archive'].includes(option) || options.has(option))
    throw new Error('Usage: download-imagemagick [--output path] [--archive path]')
  options.set(option, path)
}
const output = options.get('--output') ?? fileURLToPath(new URL('../assets/images/magick.wasm', import.meta.url))

function verify(bytes, pin) {
  if (bytes.length !== pin.bytes || createHash('sha256').update(bytes).digest('hex') !== pin.sha256)
    throw new Error('ImageMagick SHA-256 or length differs from the pinned manifest')
  if (pin.integrity && 'sha512-' + createHash('sha512').update(bytes).digest('base64') !== pin.integrity)
    throw new Error('ImageMagick archive SHA-512 integrity differs from the pinned manifest')
  return bytes
}
async function readVerified(path, pin) {
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
  try {
    const info = await file.stat()
    if (!info.isFile() || info.size !== pin.bytes) throw new Error('Unexpected ImageMagick file type or length')
    const bytes = Buffer.alloc(pin.bytes)
    let offset = 0
    while (offset < bytes.length) {
      const { bytesRead } = await file.read(bytes, offset, bytes.length - offset)
      if (!bytesRead) break
      offset += bytesRead
    }
    if ((await file.read(Buffer.alloc(1), 0, 1)).bytesRead !== 0) throw new Error('Unexpected ImageMagick file length')
    return verify(bytes.subarray(0, offset), pin)
  } finally {
    await file.close()
  }
}
async function download() {
  const response = await fetch(manifest.archive.url, { redirect: 'error', signal: AbortSignal.timeout(30_000) })
  if (!response.ok || !response.body) throw new Error('ImageMagick archive download failed: ' + response.status)
  const bytes = Buffer.alloc(manifest.archive.bytes)
  let offset = 0
  for await (const chunk of response.body) {
    if (chunk.length > bytes.length - offset) throw new Error('ImageMagick archive exceeds pinned length')
    bytes.set(chunk, offset)
    offset += chunk.length
  }
  return verify(bytes.subarray(0, offset), manifest.archive)
}

function field(header, start, end) {
  const value = header.subarray(start, end)
  const zero = value.indexOf(0)
  return value.subarray(0, zero === -1 ? value.length : zero).toString('ascii')
}
function octal(header, start, end) {
  const value = field(header, start, end).trim()
  if (!/^[0-7]+$/.test(value)) throw new Error('Invalid ImageMagick tar header')
  return Number.parseInt(value, 8)
}
function extract(compressed) {
  // The pinned archive has no extended records and expands to under 32 MiB.
  const tar = gunzipSync(compressed, { maxOutputLength: 32 * 1024 * 1024 })
  let member
  for (let at = 0; at + 512 <= tar.length;) {
    const header = tar.subarray(at, at + 512)
    if (header.every(byte => byte === 0)) {
      if (tar.length - at < 1024 || tar.subarray(at).some(byte => byte !== 0) || !member)
        throw new Error('Invalid ImageMagick tar terminator')
      return verify(member, manifest.wasm)
    }
    const name = field(header, 0, 100)
    const size = octal(header, 124, 136)
    const checksum = header.reduce((sum, byte, i) => sum + (i >= 148 && i < 156 ? 32 : byte), 0)
    if (field(header, 257, 263) !== 'ustar' || octal(header, 148, 156) !== checksum || field(header, 345, 500) ||
        !/^package\/(?:[\w.-]+\/)*[\w.-]+$/.test(name) || name.split('/').some(part => part === '.' || part === '..') ||
        (header[156] !== 0 && header[156] !== 48)) throw new Error('Unexpected ImageMagick tar member')
    const data = at + 512
    at = data + Math.ceil(size / 512) * 512
    if (at > tar.length) throw new Error('Truncated ImageMagick tar member')
    if (name === manifest.wasm.member) {
      if (member || size !== manifest.wasm.bytes) throw new Error('Unexpected ImageMagick WASM archive member')
      member = tar.subarray(data, data + size)
    }
  }
  throw new Error('Missing ImageMagick WASM archive member or tar terminator')
}

async function acquire() {
  try {
    await readVerified(output, manifest.wasm)
    return
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
  const archive = options.get('--archive')
  const bytes = extract(archive ? await readVerified(archive, manifest.archive) : await download())
  await mkdir(dirname(output), { recursive: true })
  const temporary = output + '.' + randomUUID() + '.tmp'
  const file = await open(temporary, 'wx', 0o644)
  try {
    try { await file.writeFile(bytes) } finally { await file.close() }
    try { await link(temporary, output) } catch (error) { if (error.code !== 'EEXIST') throw error }
    await readVerified(output, manifest.wasm)
  } finally {
    await unlink(temporary)
  }
}

await acquire()
console.log('Verified ' + manifest.runtimeVersion + ' SHA-256 ' + manifest.wasm.sha256)
