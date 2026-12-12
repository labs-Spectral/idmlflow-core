import { expect, test } from 'vitest'
import { repairNoteImages } from '../src/docx/note-images.js'
import type { DocxParts } from '../src/docx/package.js'
import { parseXml } from '../src/docx/xml.js'
import { budget } from './fixtures/projection-book.js'

const office = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const rels = 'http://schemas.openxmlformats.org/package/2006/relationships'
const note = 'word/_rels/footnotes.xml.rels'
const image = '<Relationship Id="rId16" Type="' + office + '/image" Target="media/rId16.jpg"/>'
function parts(main: string, local = '', media = true) {
  const pack = new Map([
    ['word/footnotes.xml', '<notes xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="' + office + '"><a:blip r:embed="rId16"/></notes>'],
    [note, '<Relationships xmlns="' + rels + '">' + local + '</Relationships>'],
    ['word/_rels/document.xml.rels', '<Relationships xmlns="' + rels + '">' + main + '</Relationships>'],
  ])
  if (media) pack.set('word/media/rId16.jpg', '')
  const parts: DocxParts = {
    paths: () => pack.keys(), has: path => pack.has(path),
    async xml(path, edit) {
      const xml = parseXml(path, new TextEncoder().encode(pack.get(path)), budget)
      const text = edit(xml)
      if (typeof text === 'string') pack.set(path, text)
    },
  }
  return { pack, parts }
}
test('repairs only an unambiguous local generated note image and preserves valid relationships', async () => {
  for (const [main, local, media] of [
    [image + image, '', true], [image, '', false], [image.replace('/image"', '/hyperlink"'), '', true],
    [image.replace('Target=', 'TargetMode="External" Target='), '', true],
    [image.replace('media/rId16.jpg', '../media/rId16.jpg'), '', true],
    [image, image.replace('/image"', '/hyperlink"'), true],
    [image, image.replace('Target=', 'TargetMode="External" Target='), true],
  ] as const) {
    const p = parts(main, local, media)
    const original = p.pack.get(note)
    await expect(repairNoteImages(p.parts)).rejects.toThrow()
    expect(p.pack.get(note)).toBe(original)
  }
  for (const local of [image, image.replace('media/rId16.jpg', 'media/other.jpg')]) {
    const p = parts('', local)
    p.pack.set('word/media/other.jpg', '')
    const original = p.pack.get(note)
    await repairNoteImages(p.parts)
    expect(p.pack.get(note)).toBe(original)
  }
})
