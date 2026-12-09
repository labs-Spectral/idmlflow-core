import assert from 'node:assert/strict'
import { inflateSync } from 'node:zlib'

// Independent PNG chunk, scanline, palette and alpha decoding for small pinned test fixtures.
function paeth(left, top, corner) {
  const delta = left + top - corner
  const distances = [Math.abs(delta - left), Math.abs(delta - top), Math.abs(delta - corner)]
  return [left, top, corner][distances.indexOf(Math.min(...distances))]
}
export function png(bytes) {
  const b = Buffer.from(bytes)
  assert.equal(b.subarray(0, 8).toString('hex'), '89504e470d0a1a0a')
  const chunks = new Map()
  for (let offset = 8; offset < b.length;) {
    const size = b.readUInt32BE(offset)
    const type = b.toString('ascii', offset + 4, offset + 8)
    const payload = b.subarray(offset + 8, offset + 8 + size)
    assert.ok(size + 12 <= b.length - offset)
    assert.ok(['IHDR', 'PLTE', 'IDAT', 'IEND', 'iCCP', 'sRGB', 'gAMA', 'cHRM', 'pHYs', 'tRNS'].includes(type), type)
    const list = chunks.get(type) ?? []
    list.push(payload)
    chunks.set(type, list)
    offset += size + 12
  }
  const header = chunks.get('IHDR')[0]
  assert.equal(header[12], 0)
  const [w, h, depth, color] = [header.readUInt32BE(0), header.readUInt32BE(4), header[8], header[9]]
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[color]
  const stride = Math.ceil(w * channels * depth / 8)
  const bpp = Math.ceil(channels * depth / 8)
  const raw = inflateSync(Buffer.concat(chunks.get('IDAT')))
  assert.equal(raw.length, h * (stride + 1))
  const pixels = []
  const palette = chunks.get('PLTE')?.[0]
  const transparency = chunks.get('tRNS')?.[0]
  let previous = Buffer.alloc(stride)
  for (let y = 0; y < h; y++) {
    const offset = y * (stride + 1)
    const filter = raw[offset]
    assert.ok(filter <= 4)
    const row = Buffer.from(raw.subarray(offset + 1, offset + 1 + stride))
    for (let x = 0; x < stride; x++) {
      const left = row[x - bpp] ?? 0
      const top = previous[x]
      const corner = previous[x - bpp] ?? 0
      row[x] += [0, left, top, (left + top) >> 1, paeth(left, top, corner)][filter]
    }
    for (let x = 0; x < w; x++) {
      const at = x * channels
      const sample = depth === 8 ? row[at] : (row[Math.floor(at * depth / 8)] >> (8 - depth - (at * depth % 8))) & ((1 << depth) - 1)
      if (color === 3) pixels.push(...palette.subarray(sample * 3, sample * 3 + 3), transparency?.[sample] ?? 255)
      else if (color === 2 || color === 6) pixels.push(...row.subarray(at, at + 3), color === 6 ? row[at + 3] : 255)
      else {
        const gray = sample * 255 / ((1 << depth) - 1)
        pixels.push(gray, gray, gray, color === 4 ? row[at + 1] : 255)
      }
    }
    previous = row
  }
  const profile = chunks.get('iCCP')?.[0]
  const density = chunks.get('pHYs')?.[0]
  const icc = profile && inflateSync(profile.subarray(profile.indexOf(0) + 2))
  if (icc) {
    // A conforming reader accepts profile data only for the image's color model.
    const model = color === 0 || color === 4 ? 'GRAY' : 'RGB '
    assert.equal(icc.toString('ascii', 16, 20), model, 'ICC color model differs from the decoded PNG')
  }
  return {
    w, h, pixels, icc,
    density: density && [density.readUInt32BE(0), density.readUInt32BE(4), density[8]],
  }
}
