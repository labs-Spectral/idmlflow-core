import { Uint8ArrayReader, ZipReader, ZipWriter } from '@zip.js/zip.js/lib/zip-core-custom.js'
import type { Entry } from '@zip.js/zip.js'
import { utf8Length } from '../pandoc/budget.js'
import { classified, failure } from '../pandoc/error.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { invalidDocx, parseXml, type XmlPart } from './xml.js'

export interface DocxParts {
  paths(): IterableIterator<string>
  has(path: string): boolean
  xml(path: string, edit: (part: XmlPart, scratch?: RuntimeLease) => string | void): Promise<void>
}
const readerOptions = { strictness: 'strict', filenameValidation: 'balanced', useWebWorkers: false, useCompressionStream: true } as const

// Input is an owned snapshot. XML callbacks borrow one expanded part. Only
// changed parts survive their callback, and every transform shares one ZIP write.
export async function editDocxPackage(input: Uint8Array<ArrayBuffer>, budget: PandocAstBudget, signal: AbortSignal,
  accounting: RuntimeAccounting | undefined, publication: RuntimeLease | undefined, edit: (parts: DocxParts) => Promise<void>) {
  const hold = accounting?.reserve({ 'DOCX ZIP directory and input ranges': 8 * input.length })
  const reader = new ZipReader(new Uint8ArrayReader(input), readerOptions)
  const entries = new Map<string, Entry>()
  const changes = new Map<string, Uint8Array<ArrayBuffer>>()
  let expanded = 0
  const limit = (message: string) => failure('limit_exceeded', 'pandoc.export', message)
  try {
    signal.throwIfAborted()
    if (input.length > budget.maxOutputBytes) throw limit('DOCX writer output exceeds budget')
    for await (const entry of reader.getEntriesGenerator()) {
      signal.throwIfAborted()
      if (entries.has(entry.filename)) throw invalidDocx('Duplicate DOCX member', entry.filename)
      if (entry.encrypted || ![0, 8].includes(entry.compressionMethod) || !Number.isSafeInteger(entry.uncompressedSize) ||
        entry.uncompressedSize < 0 || (entry.directory && entry.uncompressedSize !== 0)) throw invalidDocx('Invalid DOCX member', entry.filename)
      expanded += entry.uncompressedSize
      if (expanded > budget.maxOutputBytes || entries.size >= budget.maxNodes) throw limit('Expanded DOCX package exceeds budget')
      hold?.grow('DOCX member record', 1536 + 8 * entry.filename.length)
      entries.set(entry.filename, entry)
    }
    await edit({ paths: () => entries.keys(), has: path => entries.has(path), async xml(path, transform) {
      signal.throwIfAborted()
      const entry = entries.get(path)
      if (!entry || entry.directory) throw invalidDocx('Missing DOCX member', path)
      const scratch = accounting?.reserve({})
      try {
        let data = changes.get(path)
        if (!data) {
          scratch?.grow('DOCX expanded part and codec', 3 * entry.uncompressedSize + 2 * entry.compressedSize)
          data = new Uint8Array(entry.uncompressedSize)
          let offset = 0
          const destination = data
          await entry.getData(new WritableStream<Uint8Array>({ write(chunk) {
            if (chunk.length > destination.length - offset) throw invalidDocx('Invalid DOCX member expansion', path)
            destination.set(chunk, offset)
            offset += chunk.length
          } }), { signal, checkSignature: true, checkOverlappingEntry: true })
          if (offset !== data.length) throw invalidDocx('Incomplete DOCX member', path)
        }
        const part = parseXml(path, data, budget, scratch)
        const replacement = transform(part, scratch)
        if (replacement !== undefined && replacement !== part.source) {
          const size = utf8Length(replacement)
          expanded += size - data.length
          if (expanded > budget.maxOutputBytes) throw limit('Expanded edited DOCX exceeds budget')
          hold?.grow('edited DOCX member', size)
          const encoded = new TextEncoder().encode(replacement)
          parseXml(path, encoded, budget, scratch)
          changes.set(path, encoded)
        }
      } finally { scratch?.release() }
    } })
    signal.throwIfAborted()
    if (!changes.size) {
      publication?.grow('published DOCX', input.length)
      return input
    }
    const chunks: Uint8Array[] = []
    let length = 0
    const sink = new WritableStream<Uint8Array>({ write(chunk) {
      signal.throwIfAborted()
      if (chunk.length > budget.maxOutputBytes - length) throw limit('Final DOCX exceeds output budget')
      hold?.grow('DOCX ZIP output chunks', chunk.length + 64)
      chunks.push(chunk.slice())
      length += chunk.length
    } })
    // appendZip copies unchanged local records verbatim, including compressed
    // content and extra fields. The directory offsets are recalculated by zip.js.
    hold?.grow('DOCX ZIP writer and secondary directory', 8 * input.length + 1536 * entries.size)
    const writer = new ZipWriter(sink, { useWebWorkers: false, useCompressionStream: true, bufferedWrite: false })
    await writer.appendZip(new Uint8ArrayReader(input), { readerOptions, filter: entry => {
      signal.throwIfAborted()
      return !changes.has(entry.filename)
    } })
    for (const [path, data] of changes) {
      const entry = entries.get(path)!
      const scratch = accounting?.reserve({ 'DOCX part compression': 3 * data.length + 65536 })
      try {
        await writer.add(path, new Uint8ArrayReader(data), { entry, signal, zip64: false })
      } finally { scratch?.release() }
    }
    await writer.close(reader.comment)
    publication?.grow('published DOCX', length)
    const result = new Uint8Array(length)
    let offset = 0
    for (const chunk of chunks) { result.set(chunk, offset); offset += chunk.length }
    return result
  } catch (error) {
    signal.throwIfAborted()
    throw classified(error, 'conversion_failed', 'pandoc.export')
  } finally { try { await reader.close() } finally { hold?.release() } }
}
