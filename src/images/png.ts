export type IccColor = 'GRAY' | 'RGB '

export class PngOutputLimitError extends Error {}

const signature = [137, 80, 78, 71, 13, 10, 26, 10]
const retained = new Set(['IHDR', 'PLTE', 'IDAT', 'IEND', 'iCCP', 'sRGB', 'gAMA', 'cHRM', 'pHYs', 'tRNS'])
const crcTable = Uint32Array.from({ length: 256 }, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = (value & 1 ? 0xedb88320 : 0) ^ (value >>> 1)
  return value
})

function crc32(bytes: Uint8Array, start: number, end: number) {
  let crc = 0xffffffff
  for (let i = start; i < end; i++) crc = crcTable[(crc ^ bytes[i]) & 255] ^ (crc >>> 8)
  return (crc ^ 0xffffffff) >>> 0
}
function malformed(): never { throw new Error('Invalid PNG structure or CRC from ImageMagick') }

/** Copy only display data, while the encoder's view still owns its WASM buffer. */
export function copyDisplayPng(bytes: Uint8Array, width: number, height: number, iccColor: IccColor | undefined, maxOutputBytes: number) {
  if (!signature.every((value, i) => bytes[i] === value)) malformed()
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let outputLength = 8
  let imageData = false, endedData = false, end = false
  const chunks = new Set<string>()
  function scan(copy?: Uint8Array) {
    let written = 8
    for (let at = 8; at < bytes.length;) {
      if (bytes.length - at < 12) malformed()
      const size = view.getUint32(at)
      const next = at + size + 12
      if (next > bytes.length) malformed()
      const type = String.fromCharCode(bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7])
      const keep = retained.has(type)
      if (copy) {
        if (keep) {
          copy.set(bytes.subarray(at, next), written)
          written += next - at
        }
      } else {
        if (!/^[A-Za-z]{2}[A-Z][A-Za-z]$/.test(type) || (at === 8 && type !== 'IHDR') ||
            view.getUint32(next - 4) !== crc32(bytes, at + 4, next - 4)) malformed()
        if (!keep && type[0] === type[0].toUpperCase()) malformed()
        if (type === 'IHDR') {
          if (size !== 13 || view.getUint32(at + 8) !== width || view.getUint32(at + 12) !== height || bytes[at + 16] > 8)
            malformed()
          const color = bytes[at + 17]
          if ((iccColor === 'GRAY' && color !== 0 && color !== 4) ||
              (iccColor === 'RGB ' && color !== 2 && color !== 3 && color !== 6))
            throw new Error('PNG color type is incompatible with the embedded ICC profile')
        }
        if (type === 'IDAT') {
          if (endedData) malformed()
          imageData = true
        } else {
          if (keep && chunks.has(type)) malformed()
          if (imageData) endedData = true
          if (type === 'IEND') {
            if (size !== 0 || next !== bytes.length) malformed()
            end = true
          }
        }
        if (keep) {
          chunks.add(type)
          outputLength += next - at
          if (outputLength > maxOutputBytes) throw new PngOutputLimitError('PNG output exceeds the image output limit')
        }
      }
      at = next
    }
  }
  scan()
  if (!imageData || !end || chunks.has('iCCP') !== (iccColor !== undefined)) malformed()
  const output = new Uint8Array(outputLength)
  output.set(signature)
  scan(output)
  return output
}
