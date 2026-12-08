import { execFileSync } from 'node:child_process'
import type { PandocAstFormat } from '../../src/pandoc/port.js'

export function inspectWriter(bytes: Uint8Array, format: PandocAstFormat) {
  return JSON.parse(execFileSync('python3', ['tests/fixtures/writers/inspect_writer.py', format], { input: bytes, encoding: 'utf8' })) as {
    media: { path: string; sha256: string }[]; imageRefs: string[]; note: string; styles: Record<string, string>
    placeholderText: string; text: string; merged: boolean; nested: boolean; equation: boolean; heading: boolean
    chapterHref?: string; classNames?: string[]; referenceColor?: string
  }
}

export function inspectRepeated(bytes: Uint8Array, format: Exclude<PandocAstFormat, 'markdown'>) {
  return JSON.parse(execFileSync('python3', ['tests/fixtures/writers/inspect-repeated.py', format], {
    input: bytes, encoding: 'utf8',
  })) as { title: string; language: string; shelfmark: string[]; drawingPaths: string[]; drawingRelationships: string[]; drawingSha256: string[] }
}
