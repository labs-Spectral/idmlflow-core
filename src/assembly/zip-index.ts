import { BlobReader, ZipReader } from '@zip.js/zip.js/lib/zip-core-custom.js'
import type { Limits } from '../generated/contracts.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { PandocError } from '../pandoc/error.js'
import { failure } from '../worker/protocol.js'

export interface SourceFile {
  sourcePath: string
  size: number
  read(signal: AbortSignal): Promise<Uint8Array<ArrayBuffer>>
}

function archiveError(error: unknown) {
  if (error instanceof PandocError || (error instanceof DOMException && error.name === 'AbortError')) return error
  return error && typeof error === 'object' && 'code' in error
    ? error : failure('invalid_archive', String(error), 'assembly')
}

/** The library reads the central directory in one range. Cap that range before Blob allocation. */
class IndexReader extends BlobReader {
  private previousRead: Promise<void> = Promise.resolve()
  constructor(file: Blob, private readonly budget: number, public signal?: AbortSignal, public ranges?: RuntimeLease) { super(file) }
  // zip.js reuses one BlobReader for index traversal and every local header. Serialize
  // accounted extractions so range ownership stays with the invocation that requested it.
  async withRanges<T>(accounting: RuntimeAccounting | undefined, streamBytes: number, signal: AbortSignal,
      read: () => Promise<T>): Promise<T> {
    if (!accounting) return read()
    const previous = this.previousRead
    let release!: () => void
    this.previousRead = new Promise(resolve => { release = resolve })
    await previous
    const saved = this.ranges
    let lease: RuntimeLease | undefined
    try {
      signal.throwIfAborted()
      lease = accounting.reserve({ 'ZIP compressed stream and expanded chunks': streamBytes })
      this.ranges = lease
      return await read()
    } finally { this.ranges = saved; lease?.release(); release() }
  }
  override async readUint8Array(index: number, length: number) {
    this.signal?.throwIfAborted()
    if (!Number.isSafeInteger(index) || index < 0 || !Number.isSafeInteger(length) || length < 0 || length > this.budget) {
      throw failure('limit_exceeded', 'ZIP metadata range exceeds index budget', 'assembly')
    }
    // Range buffer, copied names/extra fields, decoded strings and parsed directory records.
    this.ranges?.grow('ZIP range and decoded metadata', 8 * length)
    return super.readUint8Array(index, length)
  }
}

export async function* zipIndex(blob: Blob, limits: Pick<Limits, 'maxPackageBytes'>, indexBudget: number, chargeMetadata: (size: number) => void, signal?: AbortSignal, accounting?: RuntimeAccounting) {
  if (blob.size > limits.maxPackageBytes) throw failure('limit_exceeded', 'Assembly ZIP exceeds package budget', 'assembly')
  const scan = accounting?.reserve({})
  const input = new IndexReader(blob, indexBudget, signal, scan)
  const reader = new ZipReader(input, {
    strictness: 'strict', filenameValidation: 'balanced', filenameEncoding: 'cp437',
    useWebWorkers: false, useCompressionStream: true,
    decodeText(raw, encoding) {
      return encoding.toLowerCase() === 'utf-8' ? new TextDecoder('utf-8', { fatal: true }).decode(raw) : undefined
    },
  })
  let charged = false
  function accountDirectory() {
    if (charged) return
    const size = reader.directoryLength
    if (size === undefined || !Number.isSafeInteger(size) || size < 0) throw failure('invalid_archive', 'Invalid central directory size', 'assembly')
    chargeMetadata(size)
    charged = true
  }
  try {
    for await (const entry of reader.getEntriesGenerator()) {
      signal?.throwIfAborted()
      accountDirectory()
      if (entry.encrypted || ![0, 8].includes(entry.compressionMethod)) {
        throw failure('invalid_archive', 'Expected an unencrypted stored or DEFLATE entry', 'assembly')
      }
      const size = entry.uncompressedSize
      if (!Number.isSafeInteger(size) || size < 0 || (entry.directory && size !== 0)) {
        throw failure('invalid_archive', 'Invalid ZIP entry size', 'assembly')
      }
      const sourcePath = entry.filename
      if (entry.directory) { yield { sourcePath, directory: true as const }; continue }
      const file: SourceFile = { sourcePath, size, async read(readSignal) {
        readSignal.throwIfAborted()
        try {
          return await input.withRanges(accounting, 2 * entry.compressedSize + 2 * size, readSignal, async () => {
            // The source lease owns the destination. This read owns range and codec buffers.
            const bytes = new Uint8Array(size)
            let offset = 0
            try {
              await entry.getData(new WritableStream<Uint8Array>({ write(chunk) {
                if (chunk.length > size - offset) throw failure('invalid_archive', 'Unexpected ZIP expansion', 'assembly')
                bytes.set(chunk, offset)
                offset += chunk.length
              } }), { signal: readSignal, checkSignature: true, checkOverlappingEntry: true })
              if (offset !== size) throw failure('invalid_archive', 'Incorrect ZIP entry length', 'assembly')
              return bytes
            } finally {
              // zip.js exposes this last-read metadata on the Entry. Keep only the central index.
              delete entry.localDirectory
            }
          })
        } catch (error) { throw archiveError(error) }
      } }
      yield { sourcePath, directory: false as const, file }
    }
    accountDirectory()
    // zip.js populates the separate EOCD comment once its entry generator finishes.
    chargeMetadata(reader.comment.byteLength)
  } catch (error) { throw archiveError(error) }
  finally {
    input.signal = undefined
    try { await reader.close() }
    finally { input.ranges = undefined; scan?.release() }
  }
}
