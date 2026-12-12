import { execFileSync } from 'node:child_process'
import { crc32 } from 'node:zlib'
import { limits } from './blocking-engine.js'

export const assemblyLimits = { ...limits, maxPackageBytes: 200000, maxEntries: 100, maxPartBytes: 100000,
  maxExpandedBytes: 200000, maxXmlTextBytes: 100000, maxXmlNodes: 10000, maxArtifactBytes: 4000000 }
export const media = new Uint8Array(execFileSync('python3', ['tests/fixtures/synthetic/media/generate.py', 'media']))
export const png = Uint8Array.from(Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=', 'base64'))
// Add a valid PNG text chunk before IEND, keeping the actual 1x1 pixels intact.
export function pngWithComment(comment: string) {
  const chunk = Buffer.from('tEXtNote\0' + comment, 'ascii')
  const length = Buffer.alloc(4)
  const checksum = Buffer.alloc(4)
  length.writeUint32BE(chunk.length - 4)
  checksum.writeUint32BE(crc32(chunk))
  return Uint8Array.from(Buffer.concat([png.subarray(0, -12), length, chunk, checksum, png.subarray(-12)]))
}

interface RawZipName {
  raw: Uint8Array
  efs?: boolean
  mode?: number
  unicodePath?: Uint8Array
  unicodeVersion?: number
  unicodeCrcFlip?: number
}

export function zip(entries: [string | RawZipName, Uint8Array, string?][], archiveComment = '') {
  const base64 = (value: Uint8Array) => Buffer.from(value).toString('base64')
  const input = JSON.stringify(entries.map(([name, bytes, comment = '']) => [
    typeof name === 'string' ? name : { ...name, raw: base64(name.raw), unicodePath: name.unicodePath && base64(name.unicodePath) },
    base64(bytes), comment,
  ]))
  return new Uint8Array(execFileSync('python3', ['tests/fixtures/assembly-zip.py', archiveComment], { input }))
}
export const file = (relativePath: string, bytes: Uint8Array) => ({ relativePath, file: new Blob([new Uint8Array(bytes)]) })
export const req = (resourceId: string, maxBytes = 8192) => ({
  sessionId: 'test', generation: 1, jobId: 1, resourceId, maxBytes, purpose: 'image' as const,
})
