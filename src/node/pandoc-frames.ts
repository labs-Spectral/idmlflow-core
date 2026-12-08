import type { Readable, Writable } from 'node:stream'
import { constants } from 'node:buffer'
import { failure } from '../pandoc/error.js'

// One fixed header (uint64 total bytes, uint32 UTF-8 JSON length), then JSON
// control data followed directly by binary payload. The header is itself charged.
const prefixBytes = 12
export const controlBytes = 65536
const invalid = () => failure('worker_failed', 'pandoc.worker', 'Invalid or incomplete Pandoc frame')
const limit = () => failure('limit_exceeded', 'pandoc.worker', 'Pandoc transport byte budget exceeded')
export type Frame = { parts: readonly Uint8Array[]; byteLength: number }
export type ReceivedFrame = { metadata: unknown; data: Uint8Array }
const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })

function checkLengths(total: number, control: number, maxDataBytes: number, maxControlBytes: number) {
  if (total < prefixBytes + control || !Number.isSafeInteger(total)) throw invalid()
  const data = total - prefixBytes - control
  if (control + prefixBytes > maxControlBytes || data > maxDataBytes || data > constants.MAX_LENGTH) throw limit()
  return data
}
export function encodeFrame(metadata: unknown, parts: readonly Uint8Array[], maxDataBytes: number, maxControlBytes = controlBytes): Frame {
  const json = JSON.stringify(metadata)
  const control = Buffer.byteLength(json)
  const total = parts.reduce((size, part) => size + part.byteLength, prefixBytes + control)
  checkLengths(total, control, maxDataBytes, maxControlBytes)
  const header = Buffer.allocUnsafe(prefixBytes + control)
  header.writeBigUInt64BE(BigInt(total)); header.writeUInt32BE(control, 8)
  header.write(json, prefixBytes, 'utf8')
  return { parts:[header, ...parts], byteLength:total }
}
export async function writeFrame(stream: Writable, frame: Frame) {
  for (const part of frame.parts) {
    if (part.byteLength) await new Promise<void>((resolve, reject) => stream.write(part, error => error ? reject(error) : resolve()))
  }
}
export async function* readFrames(source: Readable, maxDataBytes: number, maxFrames = 1): AsyncGenerator<ReceivedFrame> {
  let remainingControl = controlBytes, remainingData = maxDataBytes, count = 0
  const iterator = source[Symbol.asyncIterator]()
  let chunk: Uint8Array = new Uint8Array(0)
  async function take(length: number, allowEof = false): Promise<Uint8Array | undefined> {
    const data = new Uint8Array(length)
    let filled = 0
    while (filled < length) {
      if (!chunk.length) {
        const next = await iterator.next()
        if (next.done) {
          if (filled === 0 && allowEof) return
          throw invalid()
        }
        chunk = next.value as Uint8Array
      }
      const amount = Math.min(chunk.length, length - filled)
      data.set(chunk.subarray(0, amount), filled)
      filled += amount; chunk = chunk.subarray(amount)
    }
    return data
  }
  try {
    while (true) {
      const prefix = await take(prefixBytes, true)
      if (!prefix) return
      if (++count > maxFrames) throw invalid()
      const view = new DataView(prefix.buffer, prefix.byteOffset, prefix.length)
      const total = Number(view.getBigUint64(0)), control = view.getUint32(8)
      const length = checkLengths(total, control, remainingData, remainingControl)
      remainingControl -= prefixBytes + control
      remainingData -= length
      const metadata: unknown = JSON.parse(decoder.decode(await take(control)))
      yield { metadata, data: (await take(length))! }
    }
  } finally { await iterator.return?.() }
}
