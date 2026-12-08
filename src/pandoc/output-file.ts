import { failure, type PandocPhase } from './error.js'
import { File, OpenFile, ConsoleStdout, wasi as constants, type WASI } from '@bjorn3/browser_wasi_shim'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'

// GHC's file locking compares (device,inode). The pinned shim reports inode zero
// for every File, causing simultaneous input/output opens to conflict.
let nextInode = 1n
export class PandocFile extends File {
  private readonly inode = nextInode++
  override stat(): ReturnType<File['stat']> {
    const stat = super.stat()
    stat.ino = this.inode
    return stat
  }
}

// The shim copies iovecs out of linear memory before calling an OpenFile.
// Admit this temporary while the destination still owns its previous backing.
export type VfsPhase = { limit: number, phase: PandocPhase, additional: Map<File, OutputFile> }

export function meterWasiIo(wasi: WASI, current: () => RuntimeAccounting | undefined, currentPhase: () => VfsPhase | undefined) {
  // Files created by WASI itself can also be opened through more than one descriptor.
  // Keep one backing owner per inode and guard the shim's four allocating operations.
  for (const method of ['fd_write', 'fd_pwrite', 'fd_allocate', 'fd_filestat_set_size']) {
    const original = wasi.wasiImport[method]
    wasi.wasiImport[method] = (fd: number, ...args) => {
      const phase = currentPhase(), handle = wasi.fds[fd]
      if (phase && handle instanceof OpenFile && !(handle instanceof BoundedOpenFile)) {
        if (handle.file.readonly) return constants.ERRNO_PERM
        let backing = phase.additional.get(handle.file)
        if (!backing) {
          backing = new OutputFile(phase.limit, phase.phase, current())
          phase.additional.set(handle.file, backing)
        }
        const bounded = new BoundedOpenFile(handle.file, backing)
        bounded.file_pos = handle.file_pos
        wasi.fds[fd] = bounded
      }
      return original(fd, ...args)
    }
  }
  for (const method of ['fd_write', 'fd_pwrite', 'fd_read', 'fd_pread']) {
    const original = wasi.wasiImport[method]
    wasi.wasiImport[method] = (fd: number, ptr: number, count: number, ...rest: number[]) => {
      const accounting = current()
      if (!accounting || !wasi.fds[fd]) return original(fd, ptr, count, ...rest)
      const view = new DataView(wasi.inst.exports.memory.buffer)
      const scratch = accounting.reserve({ 'WASI iovec descriptors': 64 * count })
      try {
        let largest = 0
        const handle = wasi.fds[fd]
        const reading = method === 'fd_read' || method === 'fd_pread'
        let remaining = reading && handle instanceof OpenFile ? Math.max(0,
          handle.file.data.length - Number(method === 'fd_pread' ? rest[0] : handle.file_pos)) : Infinity
        for (let i = 0; i < count; i++) {
          const length = Math.min(view.getUint32(ptr + 8 * i + 4, true), remaining)
          largest = Math.max(largest, length)
          remaining -= length
        }
        scratch.grow('WASI I/O slice', largest)
        return original(fd, ptr, count, ...rest)
      } finally { scratch.release() }
    }
  }
}

// Preserve libc's character-device and line-buffered console behavior. A partial
// UTF-8 line belongs to this invocation even if the next write arrives much later.
export function boundedConsole(limit: number, accounting: RuntimeAccounting, write: (line: string) => void) {
  const console = ConsoleStdout.lineBuffered(write)
  let pending = 0, written = 0, retained: RuntimeLease | undefined
  const fd = new ConsoleStdout(data => {
    if (data.length > limit - written) throw failure('limit_exceeded', 'pandoc.worker', 'Pandoc console exceeds its stream limit')
    written += data.length
    let lines = 0, last = -1
    for (let i = 0; i < data.length; i++) if (data[i] === 10) { last = i; lines++ }
    const scratch = accounting.reserve({ 'WASI console decode and lines': 8 * (pending + data.length) + 64 * lines })
    try {
      console.fd_write(data)
      pending = last < 0 ? pending + data.length : data.length - last - 1
      retained?.release()
      retained = accounting.reserve({ 'WASI unterminated console line': 2 * pending })
    } finally { scratch.release() }
  })
  return { fd, release: () => retained?.release() }
}

export class OutputFile extends PandocFile {
  private backing?: RuntimeLease
  constructor(readonly limit: number, readonly phase: PandocPhase, private readonly accounting?: RuntimeAccounting) { super([]) }
  override path_open(...args: Parameters<File['path_open']>) {
    const opened = super.path_open(...args)
    if (!opened.fd_obj) return opened
    if (!this.data.length) this.backing?.release()
    const fd = new BoundedOpenFile(this, this)
    fd.file_pos = opened.fd_obj.file_pos
    return { ...opened, fd_obj: fd }
  }
  replace<T>(size: bigint, allocate: () => T) {
    if (size > BigInt(this.limit)) throw failure('limit_exceeded', this.phase, 'Pandoc output byte budget exceeded')
    const next = this.accounting?.reserve({ 'Pandoc VFS backing': Number(size) })
    try {
      const result = allocate()
      this.backing?.release()
      this.backing = next
      return result
    } catch (error) { next?.release(); throw error }
  }
  release() { this.backing?.release() }
}

class BoundedOpenFile extends OpenFile {
  constructor(file: File, private readonly output: OutputFile) { super(file) }
  override fd_allocate(offset: bigint, len: bigint) {
    const size = offset + len
    return size < this.file.size ? 0 : this.output.replace(size, () => super.fd_allocate(offset, len))
  }
  override fd_filestat_set_size(size: bigint) {
    return this.output.replace(size, () => super.fd_filestat_set_size(size))
  }
  override fd_write(data: Uint8Array) {
    const end = this.file_pos + BigInt(data.length)
    return end <= this.file.size ? super.fd_write(data) : this.output.replace(end, () => super.fd_write(data))
  }
  override fd_pwrite(data: Uint8Array, offset: bigint) {
    const end = offset + BigInt(data.length)
    return end <= this.file.size ? super.fd_pwrite(data, offset) : this.output.replace(end, () => super.fd_pwrite(data, offset))
  }
}
