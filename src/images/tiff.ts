import type { ImageConversionLimits } from './types.js'

export interface TiffMetadata {
  width: number
  height: number
  orientation: number
  color: number
  icc?: Uint8Array
}
const typeSize = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8, 4]
const knownTags = new Set([254, 255, 256, 257, 258, 262, 273, 274, 277, 278, 279, 284, 320, 322, 323, 324, 325, 330, 338, 339, 32997, 32998, 34665, 34675])

function malformed(): never { throw new Error('Malformed TIFF metadata') }

/** Validate the standalone port's classic TIFF input before any decoder acquisition. */
export function inspectTiff(bytes: Uint8Array, limits: ImageConversionLimits): TiffMetadata {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const little = bytes[0] === 73 && bytes[1] === 73
  if (bytes.length < 8 || (!little && !(bytes[0] === 77 && bytes[1] === 77))) malformed()
  const u16 = (offset: number) => view.getUint16(offset, little)
  const u32 = (offset: number) => view.getUint32(offset, little)
  if (u16(2) === 43) throw new Error('BigTIFF is unsupported')
  if (u16(2) !== 42) malformed()

  function range(offset: number, length: number) {
    if (offset < 8 || length > bytes.length - offset) malformed()
  }
  function directory(offset: number) {
    if (offset % 2 !== 0) malformed()
    range(offset, 2)
    const count = u16(offset)
    if (count > 4096) malformed()
    range(offset + 2, count * 12 + 4)
    return count
  }

  type Field = { type: number; count: number; offset: number }
  const image = u32(4)
  const fields = new Map<number, Field>()
  const size = directory(image)
  if (u32(image + 2 + size * 12) !== 0) throw new Error('TIFF contains more than one image directory')
  for (let i = 0; i < size; i++) {
    const row = image + 2 + i * 12
    const tag = u16(row)
    const type = u16(row + 2)
    const count = u32(row + 4)
    const unit = typeSize[type]
    if (!unit) malformed()
    if (tag === 34675 && count > limits.maxProfileBytes) throw new Error('TIFF ICC profile exceeds the image profile limit')
    const length = count * unit
    const offset = length > 4 ? u32(row + 8) : row + 8
    range(offset, length)
    if (!knownTags.has(tag)) continue
    if (fields.has(tag)) malformed()
    fields.set(tag, { type, count, offset })
    if (tag === 330 && count !== 0) throw new Error('TIFF contains subsidiary image directories')
    if (tag === 34665) {
      if (count !== 1 || (type !== 4 && type !== 13)) malformed()
      const exif = u32(offset)
      if (exif === image) malformed()
      directory(exif)
    }
  }
  function integers(field: Field) {
    if (field.type === 3) return (index: number) => u16(field.offset + 2 * index)
    if (field.type === 4) return (index: number) => u32(field.offset + 4 * index)
    return malformed()
  }
  function scalar(tag: number, fallback: number) {
    const entry = fields.get(tag)
    if (!entry) return fallback
    if (entry.count !== 1) malformed()
    return integers(entry)(0)
  }

  const width = scalar(256, 0), height = scalar(257, 0), orientation = scalar(274, 1)
  if (!width || !height || orientation < 1 || orientation > 8) malformed()
  if (width > Math.floor(limits.maxPixels / height)) throw new Error('TIFF dimensions exceed the image pixel limit')
  if (scalar(32997, 1) !== 1 || scalar(32998, 1) !== 1) throw new Error('TIFF image and tile depth must be one')
  if ((scalar(254, 0) & 5) !== 0 || ![1, 3].includes(scalar(255, 1)))
    throw new Error('Reduced images and transparency masks are unsupported TIFF sources')

  const color = scalar(262, -1)
  if (![0, 1, 2, 3].includes(color)) throw new Error('Unsupported TIFF photometric interpretation')
  const channels = color === 2 ? 3 : 1
  const samples = scalar(277, 1)
  const alpha = fields.get(338)
  if (!(samples === channels && !alpha) && !(samples === channels + 1 && [1, 2].includes(scalar(338, 0))))
    throw new Error('Unsupported TIFF sample or alpha layout')
  const bits = fields.get(258)
  let precision = 1
  if (bits) {
    if (bits.count !== samples) malformed()
    const depth = integers(bits)
    precision = depth(0)
    for (let i = 0; i < samples; i++) {
      if (precision < 1 || precision > 8 || depth(i) !== precision) throw new Error('Unsupported TIFF sample precision')
    }
  }
  const format = fields.get(339)
  if (format) {
    if (format.count !== samples) malformed()
    const sample = integers(format)
    for (let i = 0; i < samples; i++) {
      if (sample(i) !== 1) throw new Error('Only unsigned integer TIFF samples are supported')
    }
  }
  const palette = fields.get(320)
  if (color === 3) {
    if (palette?.type !== 3 || palette.count !== 3 * 2 ** precision) malformed()
    const channel = integers(palette)
    for (let i = 0; i < palette.count; i++) {
      if (channel(i) % 257 !== 0) throw new Error('Unsupported TIFF palette channel precision')
    }
  }
  const profile = fields.get(34675)
  if (profile) {
    if (color === 3) throw new Error('ICC profiles on palette TIFFs are unsupported')
    if (!profile.count || (profile.type !== 1 && profile.type !== 7)) malformed()
  }

  const planar = scalar(284, 1)
  if (planar !== 1 && planar !== 2) throw new Error('Unsupported TIFF planar arrangement')
  const stripOffsets = fields.get(273), stripCounts = fields.get(279)
  const tileOffsets = fields.get(324), tileCounts = fields.get(325)
  let offsets: Field, counts: Field, segments: number
  if (stripOffsets && stripCounts && !tileOffsets && !tileCounts) {
    const rows = scalar(278, 0xffffffff)
    if (rows === 0) malformed()
    offsets = stripOffsets
    counts = stripCounts
    segments = Math.ceil(height / rows)
  } else if (tileOffsets && tileCounts && !stripOffsets && !stripCounts) {
    const tileWidth = scalar(322, 0), tileHeight = scalar(323, 0)
    if (!tileWidth || !tileHeight) malformed()
    if (tileWidth > Math.floor(limits.maxPixels / tileHeight)) throw new Error('TIFF tile dimensions exceed the image pixel limit')
    offsets = tileOffsets
    counts = tileCounts
    segments = Math.ceil(width / tileWidth) * Math.ceil(height / tileHeight)
  } else return malformed()
  if (offsets.count !== segments * (planar === 1 ? 1 : samples) || counts.count !== offsets.count) malformed()
  const offsetAt = integers(offsets), sizeOf = integers(counts)
  for (let i = 0; i < offsets.count; i++) {
    const length = sizeOf(i)
    if (length === 0) malformed()
    range(offsetAt(i), length)
  }
  const icc = profile && bytes.subarray(profile.offset, profile.offset + profile.count)
  return { width, height, orientation, color, icc }
}
