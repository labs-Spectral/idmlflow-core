import { imageMagickAsset } from './asset.js'

export const wasmPageBytes = 65_536
const { initialMemoryPages, maximumMemoryPages } = imageMagickAsset.wasm

export function memoryCapPages(bytes: number) {
  const pages = bytes / wasmPageBytes
  if (!Number.isSafeInteger(pages) || pages < initialMemoryPages || pages > maximumMemoryPages)
    throw new Error('ImageMagick heap cap must be 16 MiB to 4 GiB in whole WASM pages')
  return pages
}

function encodeU32(value: number) {
  const bytes = []
  do {
    const low = value % 128
    value = Math.floor(value / 128)
    bytes.push(low + (value > 0 ? 128 : 0))
  } while (value > 0)
  return bytes
}

function malformed(): never { throw new Error('Malformed or unsupported ImageMagick WASM layout') }

/** The caller verifies the original asset pin before deriving the bounded module. */
export function boundWasmMemory(bytes: Uint8Array, maxHeapBytes: number): Uint8Array<ArrayBuffer> {
  const pages = memoryCapPages(maxHeapBytes)
  const header = [0, 97, 115, 109, 1, 0, 0, 0]
  if (!header.every((byte, i) => bytes[i] === byte)) malformed()
  let offset = header.length
  let memory: { lengthAt: number; payload: number; maximum: number; end: number } | undefined
  let imports = false
  function u32(end: number) {
    let value = 0
    for (let shift = 0; shift <= 28; shift += 7) {
      if (offset >= end) malformed()
      const byte = bytes[offset++]
      value += (byte & 127) * 2 ** shift
      if (byte < 128) {
        if (value > 0xffffffff) malformed()
        return value
      }
    }
    return malformed()
  }
  function name(end: number) {
    const size = u32(end)
    if (size > end - offset) malformed()
    offset += size
  }
  while (offset < bytes.length) {
    const id = bytes[offset++]
    const lengthAt = offset
    const size = u32(bytes.length)
    const payload = offset
    const end = offset + size
    if (end > bytes.length) malformed()
    if (id === 2) {
      if (imports) malformed()
      imports = true
      const count = u32(end)
      for (let i = 0; i < count; i++) {
        name(end)
        name(end)
        // The pinned glue imports functions only. In particular, imported memory cannot be bounded here.
        if (offset >= end || bytes[offset++] !== 0) malformed()
        u32(end)
      }
      if (offset !== end) malformed()
    } else if (id === 5) {
      if (memory || u32(end) !== 1 || u32(end) !== 1 || u32(end) !== initialMemoryPages) malformed()
      const maximum = offset
      if (u32(end) !== maximumMemoryPages || offset !== end) malformed()
      memory = { lengthAt, payload, maximum, end }
    }
    offset = end
  }
  if (!memory) malformed()
  const { lengthAt, payload, maximum, end } = memory
  const encoded = encodeU32(pages)
  const length = encodeU32(maximum - payload + encoded.length)
  const bounded = new Uint8Array(lengthAt + length.length + maximum - payload + encoded.length + bytes.length - end)
  offset = 0
  for (const part of [bytes.subarray(0, lengthAt), length, bytes.subarray(payload, maximum), encoded, bytes.subarray(end)]) {
    bounded.set(part, offset)
    offset += part.length
  }
  return bounded
}
