import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { crc32, deflateSync } from 'node:zlib'
import { assemblyLimits } from './assembly.js'
import type { MappingProfile } from '../../src/generated/contracts.js'

export const limits = { ...assemblyLimits, maxXmlDepth: 60, maxArtifactBytes: 16_000_000 }
export const budget = { maxInputBytes: 16_000_000, maxOutputBytes: 12_000_000, maxNodes: 100_000, maxDepth: 100, maxFiles: 8 }
export const mapping: MappingProfile = {
  name: 'Writers', roles: ['epigraph', 'term'], rules: [
    { source: { category: 'paragraph', name: 'Body' }, target: { kind: 'Para' } },
    { source: { category: 'paragraph', name: 'Chapter' }, target: { kind: 'Header', level: 1 } },
    { source: { category: 'paragraph', name: 'Quote' }, target: { kind: 'BlockQuote' }, roles: ['epigraph'] },
    { source: { category: 'character', name: 'Term' }, target: { kind: 'Span' }, roles: ['term'] },
    ...['Items', 'Bullets'].map(name => ({ source: { category: 'paragraph' as const, name }, target: { kind: 'NativeList' as const } })),
  ]
}
// Two visible, independently generated 48×32 RGB swatches with valid PNG CRCs.
function swatch(rgb: readonly number[]) {
  function chunk(type: string, data: Buffer) {
    const body = Buffer.concat([Buffer.from(type), data])
    const length = Buffer.alloc(4), sum = Buffer.alloc(4)
    length.writeUInt32BE(data.length); sum.writeUInt32BE(crc32(body))
    return Buffer.concat([length, body, sum])
  }
  const header = Buffer.from([0, 0, 0, 48, 0, 0, 0, 32, 8, 2, 0, 0, 0])
  const row = Buffer.from([0, ...Array.from({ length: 48 }, () => rgb).flat()])
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', header),
  chunk('IDAT', deflateSync(Buffer.concat(Array(32).fill(row)))), chunk('IEND', Buffer.alloc(0))])
}
function writerBook(...variants: string[]) {
  const book = execFileSync('python3', ['tests/fixtures/writers/book.py', ...variants])
  return [
    { name: 'Book.idml', bytes: [...book] },
    { name: 'Links/plate.tif', bytes: [73, 73, 42, 0] },
    ...['east', 'west'].map(side => ({ name: 'Links/' + side + '/photo.png', bytes: [...swatch(side === 'east' ? [33, 104, 154] : [223, 146, 48])] })),
  ]
}

export function bookFiles(endnote = false) {
  return writerBook(...(endnote ? ['endnote'] : []))
}

export function mediaDirectoryBooks() {
  const [book, plate, ...swatches] = writerBook('media-directory')
  plate.bytes = [...readFileSync('tests/fixtures/images/rgb.tif')]
  // A 2×2 JPEG swatch, generated with ImageMagick and stripped of metadata.
  const jpeg = '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAYEBQYFBAYGBQYHBwYIChAKCgkJChQODwwQFxQYGBcUFhYaHSUfGhsjHBYWICwgIyYnKSopGR8tMC0oMCUoKSj/2wBDAQcHBwoIChMKChMoGhYaKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCj/wAARCAACAAIDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAb/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFAEBAAAAAAAAAAAAAAAAAAAABf/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/AJoAkAf/2Q=='
  const images = [book, plate, ...swatches, { name: 'Links/Épreuve %#.jpg', bytes: [...Buffer.from(jpeg, 'base64')] }]
  return { images, placeholders: [book], empty: [writerBook('no-images')[0]] }
}
