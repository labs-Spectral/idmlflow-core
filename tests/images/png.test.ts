import { deflateSync } from 'node:zlib'
import { expect, test } from 'vitest'
import { copyDisplayPng } from '../../src/images/png.js'

function chunk(type: string, payload: Buffer) {
  const body = Buffer.concat([Buffer.from(type), payload])
  const data = Buffer.alloc(8 + body.length)
  data.writeUInt32BE(payload.length)
  data.set(body, 4)
  let crc = 0xffffffff
  for (const byte of body) {
    crc ^= byte
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0)
  }
  data.writeUInt32BE((crc ^ 0xffffffff) >>> 0, data.length - 4)
  return data
}
const signature = Buffer.from('89504e470d0a1a0a', 'hex')
const ihdr = chunk('IHDR', Buffer.from('00000001000000010800000000', 'hex'))
const idat = chunk('IDAT', deflateSync(Buffer.from([0, 71])))
const iend = chunk('IEND', Buffer.alloc(0))
const clean = Buffer.concat([signature, ihdr, idat, iend])
const text = chunk('tEXt', Buffer.from('key\0date'))

test('strips verified text metadata without changing pixel data or the original buffer', () => {
  const dirty = Buffer.concat([signature, ihdr, idat, text, iend])
  expect(Buffer.from(copyDisplayPng(dirty, 1, 1, undefined, clean.length))).toEqual(clean)
  expect(dirty.includes(text)).toBe(true)
  expect(() => copyDisplayPng(dirty, 1, 1, undefined, clean.length - 1)).toThrow(/output limit/i)
})

test('rejects CRC corruption even in a stripped chunk and validates final structure', () => {
  const textCorrupt = Buffer.from(text)
  textCorrupt[textCorrupt.length - 1] ^= 1
  for (const png of [
    Buffer.concat([signature, ihdr, textCorrupt, idat, iend]),
    Buffer.concat([signature, ihdr, idat, text, idat, iend]),
    Buffer.concat([clean, Buffer.alloc(1)]),
    clean.subarray(0, -1),
  ]) expect(() => copyDisplayPng(png, 1, 1, undefined, 1024)).toThrow(/PNG structure or CRC/i)
})


test('refuses a PNG color type incompatible with its expected ICC profile', () => {
  const iccp = chunk('iCCP', Buffer.concat([Buffer.from('synthetic\0\0'), deflateSync(Buffer.alloc(128))]))
  const png = Buffer.concat([signature, ihdr, iccp, idat, iend])
  expect(() => copyDisplayPng(png, 1, 1, 'RGB ', 1024)).toThrow(/PNG color type is incompatible/)
  expect(Buffer.from(copyDisplayPng(png, 1, 1, 'GRAY', 1024))).toEqual(png)
})
