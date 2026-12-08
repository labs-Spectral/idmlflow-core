/* Adapted from Pandoc 3.9 wasm/pandoc.js.
   Copyright (c) 2025 Tweag I/O Limited and John MacFarlane. MIT License.
   The upstream notice and adaptation details are in ./upstream/. */
import { WASI, OpenFile, File, ConsoleStdout, PreopenDirectory } from '@bjorn3/browser_wasi_shim'
import type { RuntimeAccounting } from '../runtime-accounting.js'
import { parseFragment } from 'parse5'
import manifest from './asset-manifest.json' with { type: 'json' }
import { classified, failure, PandocError, type PandocPhase } from './error.js'
import { OutputFile, PandocFile, meterWasiIo, boundedConsole, type VfsPhase } from './output-file.js'
import type { ExportJob, MathJob, PandocJob } from './request.js'
import type { MathMlConversionResult, PandocAstResult } from './types.js'
import { writerMimeTypes } from './types.js'
import { parsedJsonBytes, markupBytes } from './budget.js'
import { validateOwnedPandocAst } from './validate.js'

const encode = new TextEncoder(), decode = new TextDecoder('utf-8', { fatal: true })
type Reactor = WebAssembly.Exports & { memory: WebAssembly.Memory; malloc(length: number): number; __wasm_call_ctors(): void
  hs_init_with_rtsopts(argc: number, argv: number): void; convert(ptr: number, len: number): void; query(ptr: number, len: number): void }

function writer(job: ExportJob): Record<string, unknown> {
  const options: Record<string, unknown> = job.format === 'markdown' ? { to: 'markdown-smart', wrap: 'none' } :
    { to: job.format, standalone: true }
  if (job.format === 'epub') options['html-math-method'] = 'mathml'
  if (job.reference) options['reference-doc'] = job.reference
  return { from: 'json', ...options }
}

function readMath(bytes: Uint8Array, job: MathJob): MathMlConversionResult {
  const doc: unknown = JSON.parse(decode.decode(bytes))
  validateOwnedPandocAst(doc, { ...job.budget, maxInputBytes: job.budget.maxOutputBytes })
  const para = doc.blocks[0] as { t: string; c?: { t: string; c?: [{ t: string }, string] }[] } | undefined
  const math = para?.c?.[0]
  const mode = job.mode === 'inline' ? 'InlineMath' : 'DisplayMath'
  if (doc.blocks.length !== 1 || (para?.t !== 'Para' && para?.t !== 'Plain') || para.c?.length !== 1 ||
    math?.t !== 'Math' || math.c?.[0].t !== mode || !math.c[1].trim()) {
    return { status: 'unsupported', diagnostic: 'Pandoc HTML reader did not return one nonempty Math of the requested mode' }
  }
  return { status: 'converted', tex: math.c[1], converter: 'pandoc', runtimeVersion: '3.9' }
}

// A single owner serializes jobs and discards the reactor after an exception or cancellation.
export async function createPandocRuntime(binary: Uint8Array, maxHeapBytes?: number, initialization?: RuntimeAccounting) {
  if (binary.byteLength !== manifest.wasm.bytes) throw failure('asset_integrity', 'pandoc.load', 'Pandoc WASM size differs from manifest', 'pandoc.wasm')
  const bytes = new Uint8Array(binary)
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
  if (Array.from(digest, b => b.toString(16).padStart(2, '0')).join('') !== manifest.wasm.sha256) {
    throw failure('asset_integrity', 'pandoc.load', 'Pandoc WASM SHA-256 differs from manifest', 'pandoc.wasm')
  }
  const args = ['pandoc.wasm', '+RTS', '-H64m', '-RTS']
  const files = new Map<string, File>()
  const wasi = new WASI(args, [], [new OpenFile(new PandocFile([], { readonly: true })),
    ConsoleStdout.lineBuffered(line => console.log(line)), ConsoleStdout.lineBuffered(line => console.warn(line)), new PreopenDirectory('/', files)], { debug: false })
  let accounting = initialization
  let activeVfs: VfsPhase | undefined
  let consoles: ReturnType<typeof boundedConsole>[] = []
  meterWasiIo(wasi, () => accounting, () => activeVfs)
  const { instance } = await WebAssembly.instantiate(bytes, { wasi_snapshot_preview1: wasi.wasiImport })
  const reactor = instance.exports as Reactor
  wasi.initialize({ exports: reactor })
  reactor.__wasm_call_ctors()
  function setU32(ptr: number, n: number) { new DataView(reactor.memory.buffer).setUint32(ptr, n, true) }
  function allocate(bytes: Uint8Array) {
    const ptr = reactor.malloc(bytes.length)
    new Uint8Array(reactor.memory.buffer, ptr, bytes.length).set(bytes)
    return ptr
  }
  const argc = reactor.malloc(4), argv = reactor.malloc(4 * (args.length + 1))
  setU32(argc, args.length)
  args.forEach((arg, index) => setU32(argv + 4 * index, allocate(encode.encode(arg + '\0'))))
  setU32(argv + 4 * args.length, 0)
  const argvPtr = reactor.malloc(4)
  setU32(argvPtr, argv)
  reactor.hs_init_with_rtsopts(argc, argvPtr)

  function invoke(method: 'query' | 'convert', options: Record<string, unknown>, limit: number, phase: PandocPhase, outputName = 'stdout') {
    if (accounting) activeVfs = { limit, phase, additional: new Map() }
    const out = new OutputFile(limit, phase, accounting), err = new OutputFile(limit, phase, accounting), warnings = new OutputFile(Math.max(limit, 2), phase, accounting)
    files.set('stdout', outputName === 'stdout' ? out : new OutputFile(limit, phase, accounting))
    files.set('stderr', err)
    files.set('warnings', warnings)
    if (outputName !== 'stdout') files.set(outputName, out)
    if (accounting) {
      consoles = [boundedConsole(limit, accounting, line => console.log(line)), boundedConsole(limit, accounting, line => console.warn(line))]
      wasi.fds[1] = consoles[0].fd
      wasi.fds[2] = consoles[1].fd
    }
    const optionsWire = accounting?.reserve({ 'Pandoc options JSON and UTF-8': 1024 + 18 * String(options['reference-doc'] ?? '').length })
    try {
      const encoded = encode.encode(JSON.stringify(options))
      reactor[method](allocate(encoded), encoded.length)
      if (maxHeapBytes !== undefined && (!Number.isSafeInteger(maxHeapBytes) || reactor.memory.buffer.byteLength > maxHeapBytes)) {
        throw failure('limit_exceeded', phase, 'Pandoc WASM capacity exceeds profile')
      }
      const decoded = accounting?.reserve({ 'Pandoc stderr decoder and text': 4 * err.data.length, 'Pandoc warnings text and parsed log': parsedJsonBytes(warnings.data) })
      try {
        const stderr = decode.decode(err.data)
        if (stderr.startsWith('ERROR:')) throw failure('conversion_failed', phase, stderr)
        if (out.data.length + err.data.length > limit) throw failure('limit_exceeded', phase, 'Pandoc output byte budget exceeded')
        const logs: { type: string; path?: string; for?: string }[] = warnings.data.length ? JSON.parse(decode.decode(warnings.data)) : []
        const missing = logs.find(log => log.type === 'CouldNotFetchResource')
        if (missing) throw failure('resource_missing', phase, 'Pandoc could not resolve an explicit VFS resource', missing.path ?? missing.for)
        if (logs.some(log => /CouldNot(Embed|ConvertImage)/.test(log.type))) throw failure('conversion_failed', phase, 'Pandoc could not embed a supplied resource')
        if (logs.some(log => log.type === 'CouldNotConvertTeXMath')) throw failure('conversion_failed', phase, 'Pandoc could not convert TeX math')
        const dropped = logs.find(log => ['InlineNotRendered','BlockNotRendered','MissingCharacter'].includes(log.type))
        if (dropped) throw failure('conversion_failed', phase, 'Pandoc lost writer content: ' + dropped.type)
        return { bytes: out.data, stderr }
      } finally { decoded?.release() }
    } finally { optionsWire?.release() }
  }

  const version = JSON.parse(decode.decode(invoke('query', { query: 'version' }, 1024, 'pandoc.load').bytes))
  if (version !== manifest.runtimeVersion) throw failure('incompatible_version', 'pandoc.load', 'Unexpected Pandoc runtime version', 'pandoc.wasm')
  function clear() {
    if (activeVfs) {
      for (const channel of consoles) channel.release()
      consoles = []
      for (const file of activeVfs.additional.values()) file.release()
      wasi.fds[1] = ConsoleStdout.lineBuffered(line => console.log(line))
      wasi.fds[2] = ConsoleStdout.lineBuffered(line => console.warn(line))
      activeVfs = undefined
    }
    for (const file of files.values()) if (file instanceof OutputFile) file.release()
    files.clear()
  }
  clear()
  initialization = accounting = undefined
  return function run(job: PandocJob, jobAccounting?: RuntimeAccounting): PandocAstResult | MathMlConversionResult {
    accounting = jobAccounting
    const working = accounting?.reserve({})
    function input(name: string, data: Uint8Array) {
      working?.grow('Pandoc VFS input', data.byteLength)
      files.set(name, new PandocFile(data, { readonly: true }))
    }
    function reply<T extends PandocAstResult | MathMlConversionResult>(result: T) {
      // File backing is transferred. The outgoing text, structured serialization
      // and recipient string can coexist with that backing and the VFS inputs.
      const text = 'bytes' in result ? result.stderr : result.status === 'converted' ? result.tex : result.diagnostic
      working?.grow('Pandoc reply text and structured clone', 6 * text.length)
      return result
    }
    try {
      input('stdin', job.input)
      if (job.kind === 'math') {
        const parser = accounting?.reserve({ 'MathML decoded HTML fragment': markupBytes(job.input, true) })
        try {
          const roots = parseFragment(decode.decode(job.input)).childNodes.filter(n => n.nodeName !== '#comment' && !('value' in n && !n.value.trim()))
          if (roots.length !== 1 || !('tagName' in roots[0]) || roots[0].tagName !== 'math') {
            return reply({ status: 'unsupported', diagnostic: 'Expected a single MathML element' })
          }
        } finally { parser?.release() }
        const result = invoke('convert', { from: 'html', to: 'json' }, job.budget.maxOutputBytes, 'pandoc.math')
        working?.grow('Pandoc math JSON parse and validation', parsedJsonBytes(result.bytes))
        return reply(readMath(result.bytes, job))
      }
      for (const [name, bytes] of job.files) input(name, bytes)
      const output = 'output.' + (job.format === 'markdown' ? 'md' : job.format)
      const result = invoke('convert', { ...writer(job), 'output-file': output }, job.budget.maxOutputBytes, 'pandoc.export', output)
      return reply({ ...result, mimeType: writerMimeTypes[job.format], runtimeVersion: '3.9' })
    } catch (error) {
      if (job.kind === 'math') throw classified(error, 'conversion_failed', 'pandoc.math', job.sourceId)
      const part = error instanceof PandocError && error.diagnostic.code === 'limit_exceeded'
        ? 'output.' + (job.format === 'markdown' ? 'md' : job.format) : job.reference
      throw classified(error, 'conversion_failed', 'pandoc.export', part)
    } finally { clear(); working?.release(); accounting = undefined }
  }
}
