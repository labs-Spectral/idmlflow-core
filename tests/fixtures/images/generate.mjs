// Generates original TIFF rasters and their grayscale ICC fixture without external assets.
import { writeFileSync } from 'node:fs'

const short = values => [3, values]
const long = (...values) => [4, values]
const rational = (numerator, denominator) => [5, [numerator, denominator]]
const sizes = { 1: 1, 2: 1, 3: 2, 4: 4, 5: 4, 7: 1, 13: 4 }
const folder = new URL('./', import.meta.url)
const save = (name, bytes) => writeFileSync(new URL(name, folder), bytes)

function grayProfile() {
  return makeProfile('GRAY', [
    ['wtpt', Buffer.from('58595a20000000000000f6d6000100000000d32d', 'hex')],
    ['kTRC', Buffer.from('63757276000000000000000102330000', 'hex')],
    ['desc', Buffer.concat([Buffer.from('desc\0\0\0\0\0\0\0\x0eSynthetic Gray\0'), Buffer.alloc(78)])],
    ['cprt', Buffer.from('text\0\0\0\0CC0 synthetic test profile\0')],
  ])
}

function rgbProfile() {
  const xyz = (...components) => {
    const bytes = Buffer.from('58595a2000000000000000000000000000000000', 'hex')
    components.forEach((component, i) => bytes.writeInt32BE(Math.round(component * 65536), 8 + 4 * i))
    return bytes
  }
  const gamma = Buffer.from('63757276000000000000000102330000', 'hex')
  const bytes = makeProfile('RGB ', [
    ['wtpt', xyz(0.9642, 1, 0.8249)],
    ['rXYZ', xyz(0.4361, 0.2225, 0.0139)],
    ['gXYZ', xyz(0.3851, 0.7169, 0.0971)],
    ['bXYZ', xyz(0.1431, 0.0606, 0.7141)],
    ['rTRC', gamma], ['gTRC', gamma], ['bTRC', gamma],
    ['cprt', Buffer.from('text\0\0\0\0CC0 synthetic test profile\0')],
  ], 524)
  // Padding deliberately matches a size and CRC recognized by the pinned PNG encoder.
  // All profile tags remain independently generated.
  Buffer.from('614ce62b', 'hex').copy(bytes, bytes.length - 4)
  return bytes
}

function makeProfile(color, tags, size = 0) {
  const header = Buffer.alloc(132 + tags.length * 12)
  header.writeUInt32BE(0x02100000, 8)
  header.write('mntr' + color + 'XYZ ', 12)
  header.writeUInt16BE(2026, 24)
  header.writeUInt16BE(1, 26)
  header.writeUInt16BE(1, 28)
  header.write('acsp', 36)
  Buffer.from('0000f6d6000100000000d32d', 'hex').copy(header, 68)
  header.writeUInt32BE(tags.length, 128)
  let offset = header.length
  const parts = [header]
  tags.forEach(([name, tag], i) => {
    const row = 132 + i * 12
    header.write(name, row)
    header.writeUInt32BE(offset, row + 4)
    header.writeUInt32BE(tag.length, row + 8)
    const padding = Buffer.alloc((4 - (tag.length % 4)) % 4)
    parts.push(tag, padding)
    offset += tag.length + padding.length
  })
  const length = Math.max(offset, size)
  header.writeUInt32BE(length)
  return Buffer.concat(parts, length)
}

const icc = grayProfile()
const gray = [10, 80, 155, 201, 223, 244]
function tiff({ pixels = gray, big = false, tags = [], exif = 0, pages = false } = {}) {
  const fields = new Map([
    [256, long(3)], [257, long(2)], [258, short([8])], [259, short([1])],
    [262, short([1])], [273, long(0)], [277, short([1])], [278, long(2)],
    [279, long(pixels.length)], [282, rational(300, 1)], [283, rational(150, 1)],
    [296, short([2])],
    ...tags,
  ])
  if (exif) fields.set(34665, [exif, [0]])
  const ordered = [...fields].sort(([left], [right]) => left - right)
  const ifdSize = 2 + ordered.length * 12 + 4
  const exifSize = exif ? 18 : 0
  const afterTables = 8 + ifdSize * (pages ? 2 : 1) + exifSize
  const extraSize = ordered.reduce((sum, [, [kind, values]]) => {
    const length = sizes[kind] * values.length
    return length > 4 ? sum + length + (length % 2) : sum
  }, 0)
  const pixelOffset = afterTables + extraSize
  fields.get(273)[1][0] = pixelOffset
  if (exif) fields.get(34665)[1][0] = afterTables - exifSize
  const output = Buffer.alloc(pixelOffset + pixels.length)
  const view = new DataView(output.buffer)
  const u16 = (offset, value) => view.setUint16(offset, value, !big)
  const u32 = (offset, value) => view.setUint32(offset, value, !big)
  output.write(big ? 'MM' : 'II')
  u16(2, 42)
  u32(4, 8)
  u16(8, ordered.length)
  let nextData = afterTables
  ordered.forEach(([tag, [kind, values]], i) => {
    const row = 10 + 12 * i
    const size = sizes[kind]
    const length = size * values.length
    const data = length > 4 ? nextData : row + 8
    u16(row, tag)
    u16(row + 2, kind)
    u32(row + 4, kind === 5 ? values.length / 2 : values.length)
    if (length > 4) {
      u32(row + 8, nextData)
      nextData += length + (length % 2)
    }
    values.forEach((value, index) => {
      const offset = data + size * index
      if (size === 4) u32(offset, value)
      else if (size === 2) u16(offset, value)
      else output[offset] = value
    })
  })
  if (pages) {
    output.copy(output, 8 + ifdSize, 8, 8 + ifdSize)
    u32(8 + ifdSize - 4, 8 + ifdSize)
  }
  if (exif) {
    const off = afterTables - exifSize
    u16(off, 1)
    u16(off + 2, 36864) // ExifVersion, an inline UNDEFINED field.
    u16(off + 4, 7)
    u32(off + 6, 4)
    output.write('0232', off + 10)
  }
  output.set(pixels, pixelOffset)
  return output
}

const rgb = [255, 0, 10, 0, 255, 20, 0, 30, 255, 101, 102, 103, 37, 19, 93, 219, 39, 25]
const neutralRgb = gray.flatMap(value => [value, value, value])
const alpha = [255, 64, 128, 230, 123, 33]
const grayAlpha = gray.flatMap((value, i) => [value, alpha[i]])
const rgba = rgb.flatMap((value, index) => index % 3 === 2 ? [value, alpha[Math.floor(index / 3)]] : [value])
const rgbTags = [[262, short([2])], [277, short([3])], [258, short([8, 8, 8])]]
const alphaTags = [...rgbTags, [277, short([4])], [258, short([8, 8, 8, 8])], [338, short([2])]]
const colorMap = Array(768).fill(0)
colorMap[0] = 65535
colorMap[257] = 65535
colorMap[514] = 65535

save('gray.tif', tiff())
save('gray-oriented-icc.tif', tiff({ tags: [[274, short([6])], [34675, [7, [...icc]]]], exif: 4 }))
save('gray-alpha-icc.tif', tiff({
  pixels: grayAlpha,
  tags: [[277, short([2])], [258, short([8, 8])], [338, short([2])], [34675, [7, [...icc]]]],
}))
for (const [color, polarity] of [[0, 'white-zero'], [1, 'black-zero']]) {
  // Two 9-pixel rows with nonzero padding to detect byte alignment errors.
  save(`bitmap-${polarity}.tif`, tiff({
    pixels: [0x9b, 0xff, 0x45, 0x7f],
    tags: [[256, long(9)], [258, short([1])], [262, short([color])]],
  }))
}
save('gray.icc', icc)
save('gray-exif-ifd13.tif', tiff({ big: true, exif: 13 }))
save('rgb.tif', tiff({ pixels: rgb, big: true, tags: rgbTags }))
const rgbIcc = rgbProfile()
save('rgb.icc', rgbIcc)
save('rgb-icc.tif', tiff({ pixels: rgb, tags: [...rgbTags, [34675, [7, [...rgbIcc]]]] }))
save('neutral-rgb-icc.tif', tiff({ pixels: neutralRgb, tags: [...rgbTags, [34675, [7, [...rgbIcc]]]] }))
save('rgba.tif', tiff({ pixels: rgba, tags: alphaTags }))
save('rgba-icc.tif', tiff({ pixels: rgba, tags: [...alphaTags, [34675, [7, [...rgbIcc]]]] }))
save('palette.tif', tiff({ pixels: [0, 1, 2, 2, 0, 1], tags: [[262, short([3])], [320, short(colorMap)]] }))
const palettePixels = [0, 1, 2, 2, 0, 1]
// 8-bit channel values expand exactly to TIFF's 16-bit ColorMap grid.
colorMap[256] = 128 * 257
save('palette-midgrid.tif', tiff({ pixels: palettePixels, tags: [[262, short([3])], [320, short(colorMap)]] }))
colorMap[0] = 65534
save('palette-mixed-precision.tif', tiff({ big: true, pixels: palettePixels, tags: [[262, short([3])], [320, short(colorMap)]] }))
save('multipage.tif', tiff({ pages: true }))
save('precision16.tif', tiff({ pixels: gray.flatMap(value => [0, value]), tags: [[258, short([16])]] }))
save('float.tif', tiff({ tags: [[339, short([3])]] }))
save('separated.tif', tiff({ tags: [[262, short([5])]] }))
const cmyk = [0, 0, 0, 0, 50, 200, 0, 0, 240, 0, 0, 100, 200, 0, 150, 30, 0, 0, 0, 255, 255, 255, 255, 255]
const cmykTags = [[262, short([5])], [277, short([4])], [258, short([8, 8, 8, 8])]]
save('cmyk-unprofiled.tif', tiff({ pixels: cmyk, tags: cmykTags }))
save('cmyk-wrong-icc.tif', tiff({ pixels: cmyk, tags: [...cmykTags, [34675, [7, [...icc]]]] }))
save('named-inks.tif', tiff({
  pixels: cmyk,
  tags: [...cmykTags, [332, short([2])], [333, [2, [...Buffer.from('Blue\0Red\0Green\0Black\0')]]], [334, short([4])]],
}))
const corruptIcc = Buffer.from(icc)
corruptIcc.writeUInt32BE(icc.length, 136) // Point its first tag beyond the declared profile.
save('gray-invalid-icc.tif', tiff({ tags: [[34675, [7, [...corruptIcc]]]] }))
save('image-depth.tif', tiff({ tags: [[32997, long(2)]] }))
save('tile-depth.tif', tiff({ tags: [[32998, long(2)]] }))
save('hostile-geometry.tif', tiff({ tags: [[256, long(0xffffffff)], [257, long(0xffffffff)]] }))
save('bigtiff.tif', Buffer.from('49492b00080000000000000000000000', 'hex'))
save('malformed.tif', tiff().subarray(0, 16))
