// Test-only observation in the real module Worker. All production asset checks still run.
const nativeInstantiate = WebAssembly.instantiate.bind(WebAssembly)
const epoch = () => performance.timeOrigin + performance.now()
const sample = (kind, fields = {}) => self.postMessage({ qualification: { kind, at: epoch(), ...fields } })
const fault = new URL(location.href).searchParams.has('fault')
let current
self.addEventListener('message', (event) => {
  if (event.data.kind === 'run' || event.data.job) current = event.data
})
// The verified Pandoc runtime clears this Map after each query/job. Inspect only
// that VFS, recording shared/independent backing before its actual retirement.
const nativeClear = Map.prototype.clear
Map.prototype.clear = function () {
  if (!this.has('stdout') || !this.has('stderr') || !this.has('warnings')) return nativeClear.call(this)
  const entries = [...this].map(([name, file]) => {
    const original = name === 'stdin' ? current?.job?.input : current?.job?.files?.get(name)
    return {
      name,
      bytes: file.data.byteLength,
      sharesRequestBuffer: original ? original.buffer === file.data.buffer : null,
    }
  })
  const result = nativeClear.call(this)
  sample('vfs-retired', { owner: 'pandoc', entries, remainingFiles: this.size })
  return result
}
// This synchronous WASM function calls an entry witness, then remains in a WASM
// loop while the imported deadline check returns true (at most five seconds).
const block = new WebAssembly.Module(
  Uint8Array.from([
    0, 97, 115, 109, 1, 0, 0, 0, 1, 8, 2, 96, 0, 0, 96, 0, 1, 127, 2, 21, 2, 1, 101, 5, 101, 110, 116, 101, 114, 0,
    0, 1, 101, 5, 97, 103, 97, 105, 110, 0, 1, 3, 2, 1, 0, 7, 7, 1, 3, 114, 117, 110, 0, 2, 10, 13, 1, 11, 0, 16,
    0, 3, 64, 16, 1, 13, 0, 11, 11,
  ]),
)
WebAssembly.instantiate = async (bytes, imports) => {
  const io = { read: 0, write: 0 }
  let memory
  const wasi = imports.wasi_snapshot_preview1
  if (wasi) {
    const traced = { ...wasi }
    // A DOCX embeds its creation time. Exact capacity replays require identical
    // writer input, including wall time. Monotonic clocks and timings stay live.
    const epochNs = new URL(location.href).searchParams.get('writerEpochNs')
    if (epochNs) {
      traced.clock_time_get = (clock, precision, ptr) => {
        const status = wasi.clock_time_get(clock, precision, ptr)
        if (!status && clock === 0 && memory) new DataView(memory.buffer).setBigUint64(ptr, BigInt(epochNs), true)
        return status
      }
    }
    for (const [method, counter] of [
      ['fd_read', 'read'],
      ['fd_write', 'write'],
    ]) {
      traced[method] = (...args) => {
        const status = wasi[method](...args)
        if (!status && memory) io[counter] += new DataView(memory.buffer).getUint32(args[3], true)
        return status
      }
    }
    imports = { ...imports, wasi_snapshot_preview1: traced }
  }
  const loaded = await nativeInstantiate(bytes, imports)
  const wasm = loaded.instance.exports
  memory = wasm.memory
  const owner = wasi ? 'pandoc' : 'idml'
  sample('instantiated', { owner, heapBytes: memory.buffer.byteLength, assetBytes: bytes.byteLength })
  const exports = { ...wasm }
  for (const method of ['rawengine_open', 'rawengine_call', 'convert', 'query']) {
    if (!wasm[method]) continue
    exports[method] = (...args) => {
      if (fault && current?.operation === 'inspect' && method === 'rawengine_call') {
        const end = epoch() + 5000
        const bounded = new WebAssembly.Instance(block, {
          e: {
            enter: () => sample('blocked-entry', { generation: current.generation, jobId: current.jobId }),
            again: () => (epoch() < end ? 1 : 0),
          },
        })
        bounded.exports.run()
        sample('blocked-exit')
      }
      const before = { ...io }
      const result = wasm[method](...args)
      const job = current?.job
      sample('completed-call', {
        owner,
        method,
        heapBytes: memory.buffer.byteLength,
        vfsReadBytes: io.read - before.read,
        vfsWriteBytes: io.write - before.write,
        requestBytes: job?.input.byteLength ?? 0,
        files:
          job?.kind === 'export' ? [...job.files].map(([name, data]) => ({ name, bytes: data.byteLength })) : [],
      })
      return result
    }
  }
  return { ...loaded, instance: { exports } }
}
