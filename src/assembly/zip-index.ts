import { BlobReader, ZipReader, type Entry, type FileEntry } from '@zip.js/zip.js/lib/zip-core-custom.js'
import type { Limits } from '../generated/contracts.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { PandocError } from '../pandoc/error.js'
import { failure } from '../worker/protocol.js'
import { normalizePath } from './path.js'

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

type ZipIndexEntry = { sourcePath: string } & (
  | { directory: true }
  | { directory: false, file: SourceFile }
)
type AuthoritativeEncoding = 'efs' | 'unicode-path'
type AssemblyZipEncoding = AuthoritativeEncoding | 'utf-8' | 'cp437'
type AssemblyZipMetadata = { sourcePath: string, relativePath: string, encoding: AssemblyZipEncoding, size: number }
export type AssemblyZipIndexEntry = AssemblyZipMetadata & (
  | { directory: true, appleDouble: false }
  | { directory: false, appleDouble: true }
  | { directory: false, appleDouble: false, file: SourceFile }
)
export interface AssemblyZipIndexOptions { mode: 'assembly', maxEntries: number }

interface AssemblyZipCandidate {
  entry: Entry
  declaredPath: string
  authority?: AuthoritativeEncoding
  utf8Path?: string
}
const strictUtf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })

function authoritativePath(bytes: Uint8Array, encoding: AuthoritativeEncoding) {
  try { return strictUtf8.decode(bytes) }
  catch { throw failure('invalid_archive', 'Invalid UTF-8 in ZIP ' + encoding + ' filename', 'assembly') }
}

// Sorting with the trailing separator makes every file immediately precede its first descendant.
export function rejectFileParents(paths: ReadonlyMap<string, unknown>) {
  const sorted = Array.from(paths, ([path, file]) => ({ prefix: path + '/', file }))
    .sort((a, b) => a.prefix < b.prefix ? -1 : a.prefix > b.prefix ? 1 : 0)
  for (let i = 1; i < sorted.length; i++) {
    const parent = sorted[i - 1]
    if (parent.file && sorted[i].prefix.startsWith(parent.prefix)) {
      throw failure('ambiguous_path', 'An assembly file is also a directory', 'assembly')
    }
  }
}

export function zipIndex(blob: Blob, limits: Pick<Limits, 'maxPackageBytes'>, indexBudget: number,
  chargeMetadata: (size: number) => void, signal?: AbortSignal, accounting?: RuntimeAccounting): AsyncGenerator<ZipIndexEntry>
export function zipIndex(blob: Blob, limits: Pick<Limits, 'maxPackageBytes'>, indexBudget: number,
  chargeMetadata: (size: number) => void, signal: AbortSignal | undefined, accounting: RuntimeAccounting | undefined,
  options: AssemblyZipIndexOptions): AsyncGenerator<AssemblyZipIndexEntry>
export async function* zipIndex(blob: Blob, limits: Pick<Limits, 'maxPackageBytes'>, indexBudget: number,
    chargeMetadata: (size: number) => void, signal?: AbortSignal, accounting?: RuntimeAccounting,
    options?: AssemblyZipIndexOptions): AsyncGenerator<ZipIndexEntry | AssemblyZipIndexEntry> {
  if (blob.size > limits.maxPackageBytes) throw failure('limit_exceeded', 'Assembly ZIP exceeds package budget', 'assembly')
  const scan = accounting?.reserve({})
  const input = new IndexReader(blob, indexBudget, signal, scan)
  const candidates: AssemblyZipCandidate[] = []
  let pendingName = ''
  let useUtf8 = true
  const reader = new ZipReader(input, {
    strictness: 'strict', filenameValidation: 'balanced', filenameEncoding: 'cp437',
    useWebWorkers: false, useCompressionStream: true,
    decodeText(raw, encoding, type) {
      if (encoding.toLowerCase() !== 'utf-8') return undefined
      if (options && type === 'filename') return authoritativePath(raw, 'efs')
      return new TextDecoder('utf-8', { fatal: true }).decode(raw)
    },
    normalizeFilename: options && (name => {
      accountDirectory()
      if (candidates.length >= options.maxEntries) throw failure('limit_exceeded', 'Assembly entry count', 'assembly')
      scan?.grow('assembly ZIP filename staging', 256)
      pendingName = name
      // The parser's strict duplicate check would use the provisional CP437 name.
      // Keep its structural checks and directory detection, then validate selected names below.
      return String(candidates.length) + (name.endsWith('/') ? '/' : '')
    }),
  })
  let charged = false
  function accountDirectory() {
    if (charged) return
    const size = reader.directoryLength
    if (size === undefined || !Number.isSafeInteger(size) || size < 0) throw failure('invalid_archive', 'Invalid central directory size', 'assembly')
    chargeMetadata(size)
    charged = true
  }
  function sourceFile(entry: FileEntry, sourcePath: string, size: number): SourceFile {
    return { sourcePath, size, async read(readSignal) {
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
      if (!options) {
        const sourcePath = entry.filename
        if (entry.directory) yield { sourcePath, directory: true }
        else yield { sourcePath, directory: false, file: sourceFile(entry, sourcePath, size) }
        continue
      }
      if (entry.symlink) throw failure('invalid_archive', 'Assembly ZIP contains a symbolic link', 'assembly')
      // The upper word stores st_mode, even when zip.js omits its optional unixMode property.
      const unixType = (entry.externalFileAttributes >>> 16) & 0o170000
      if (unixType !== 0 && unixType !== 0o100000 && unixType !== 0o040000) {
        throw failure('invalid_archive', 'Assembly ZIP contains an unsupported Unix file type', 'assembly')
      }
      if (!Number.isSafeInteger(entry.compressedSize) || entry.compressedSize < 0 || entry.compressedSize > blob.size) {
        throw failure('invalid_archive', 'Invalid ZIP compressed entry size', 'assembly')
      }

      const candidate: AssemblyZipCandidate = { entry, declaredPath: pendingName }
      pendingName = ''
      const unicodePath = entry.extraFieldUnicodePath
      if (entry.bitFlag?.languageEncodingFlag) {
        candidate.authority = 'efs'
      } else if (unicodePath?.valid) {
        scan?.grow('assembly ZIP Unicode path decoding', 4 * unicodePath.data.byteLength)
        candidate.declaredPath = authoritativePath(unicodePath.data.subarray(5), 'unicode-path')
        candidate.authority = 'unicode-path'
      } else if (useUtf8) {
        scan?.grow('assembly ZIP UTF-8 filename detection', 4 * entry.rawFilename.byteLength)
        try { candidate.utf8Path = strictUtf8.decode(entry.rawFilename) }
        catch { useUtf8 = false }
      }
      candidates.push(candidate)
    }
    accountDirectory()
    if (options) {
      const paths = new Map<string, boolean>()
      const resolved: { entry: Entry, metadata: AssemblyZipMetadata }[] = []
      for (const { entry, declaredPath, authority, utf8Path } of candidates) {
        signal?.throwIfAborted()
        const sourcePath = !authority && useUtf8 ? utf8Path! : declaredPath
        const encoding = authority ?? (useUtf8 ? 'utf-8' : 'cp437')
        scan?.grow('assembly ZIP normalized filename and namespace', 24 * sourcePath.length)
        const relativePath = normalizePath(sourcePath)
        if (!entry.directory && /[\\/]$/u.test(sourcePath)) throw failure('invalid_path', 'Expected an assembly file', 'assembly')
        if (paths.has(relativePath)) throw failure('ambiguous_path', 'Duplicate normalized assembly path', 'assembly')
        paths.set(relativePath, !entry.directory)
        resolved.push({ entry, metadata: { sourcePath, relativePath, encoding, size: entry.uncompressedSize } })
      }
      rejectFileParents(paths)
      for (const { entry, metadata } of resolved) {
        signal?.throwIfAborted()
        if (entry.directory) {
          yield { ...metadata, directory: true, appleDouble: false }
        } else {
          const { sourcePath, relativePath, size } = metadata
          const basename = relativePath.lastIndexOf('/') + 1
          if (relativePath.startsWith('__MACOSX/') && relativePath.startsWith('._', basename) && relativePath.length > basename + 2) {
            yield { ...metadata, directory: false, appleDouble: true }
          } else {
            yield { ...metadata, directory: false, appleDouble: false, file: sourceFile(entry, sourcePath, size) }
          }
        }
      }
    }
    // zip.js populates the separate EOCD comment once its entry generator finishes.
    chargeMetadata(reader.comment.byteLength)
  } catch (error) { throw archiveError(error) }
  finally {
    // A visible SourceFile retains the reader for later local-header checks.
    // Clear the scan state reachable through the reader's normalization callback.
    candidates.length = 0
    pendingName = ''
    input.signal = undefined
    try { await reader.close() }
    finally { input.ranges = undefined; scan?.release() }
  }
}
