import { isContract } from '../generated/validation.js'
import type { Output } from '../generated/contracts.js'
import { failure } from '../pandoc/error.js'
import { controlBytes, encodeFrame, type ReceivedFrame } from './pandoc-frames.js'
export { controlBytes } from './pandoc-frames.js'
import { effectiveBudget } from '../pandoc/budget.js'
import { checkFilename } from '../pandoc/resources.js'
import type { PandocJob } from '../pandoc/request.js'
import { writerMimeTypes, type MathMlConversionResult, type PandocAstResult } from '../pandoc/types.js'

export type Result = PandocAstResult | MathMlConversionResult
export type Request = { job: PandocJob; wasm: Uint8Array; maxRssBytes: number }
export type Outcome = { ok: true; result: Result } | { ok: false; error: Output.Diagnostic }
export const invalidReply = () => failure('worker_failed', 'pandoc.worker', 'Invalid Pandoc child protocol')
export const outputLimit = () => failure('limit_exceeded', 'pandoc.worker', 'Pandoc transport byte budget exceeded')
export const rssLimit = () => failure('limit_exceeded', 'pandoc.worker', 'Pandoc child exceeded its RSS limit')
export const timeout = () => failure('limit_exceeded', 'pandoc.worker', 'Pandoc deadline exceeded')
export function positive(value: number) { return Number.isSafeInteger(value) && value > 0 }

export function checkJob(job: PandocJob) {
  const budget = effectiveBudget(job.budget)
  if (!(job.input instanceof Uint8Array)) throw invalidReply()
  let bytes = job.input.byteLength, overhead = 0
  if (job.kind === 'export') {
    if (!Object.hasOwn(writerMimeTypes, job.format) || !(job.files instanceof Map) || job.files.size > budget.maxFiles) throw invalidReply()
    for (const [name, file] of job.files) {
      checkFilename(name)
      if (!(file instanceof Uint8Array)) throw invalidReply()
      // Count a fixed per-file envelope as well as its UTF-8 filename.
      overhead += 32 + Buffer.byteLength(name)
      if (overhead > controlBytes) throw outputLimit()
      bytes += file.byteLength
    }
    if (job.reference !== undefined && !job.files.has(job.reference)) throw invalidReply()
    if (job.reference) overhead += Buffer.byteLength(job.reference)
  } else if (job.kind !== 'math' || !['inline','display'].includes(job.mode)) throw invalidReply()
  if (overhead > controlBytes || bytes > budget.maxInputBytes) throw outputLimit()
}

function exactFields(value: object, fields: readonly string[]) {
  const keys = Object.keys(value)
  return keys.length === fields.length && fields.every(key => Object.hasOwn(value, key))
}

export function checkOutcome(message: unknown, job: PandocJob): Outcome {
  if (!message || typeof message !== 'object' || !('ok' in message)) throw invalidReply()
  if (message.ok === false && exactFields(message, ['ok', 'error']) && 'error' in message && isContract('Diagnostic', message.error)) {
    if (Buffer.byteLength(JSON.stringify(message.error)) > controlBytes) throw outputLimit()
    const { locator, part } = message.error
    if (locator === undefined || part === undefined) throw invalidReply()
    return { ok: false, error: { ...message.error, locator, part } }
  }
  if (message.ok !== true || !exactFields(message, ['ok', 'result']) || !('result' in message) || !message.result || typeof message.result !== 'object') throw invalidReply()
  const result = message.result as Result
  let size: number
  if (job.kind === 'export' && exactFields(result, ['bytes', 'mimeType', 'stderr', 'runtimeVersion']) && 'bytes' in result && result.bytes instanceof Uint8Array && typeof result.stderr === 'string' &&
      result.runtimeVersion === '3.9' && result.mimeType === writerMimeTypes[job.format]) {
    size = result.bytes.byteLength + Buffer.byteLength(result.stderr)
  } else if (job.kind === 'math' && exactFields(result, ['status', 'tex', 'converter', 'runtimeVersion']) && 'status' in result && result.status === 'converted' && typeof result.tex === 'string' && result.tex.trim() &&
      result.runtimeVersion === '3.9' && result.converter === 'pandoc') {
    size = Buffer.byteLength(result.tex)
  } else if (job.kind === 'math' && exactFields(result, ['status', 'diagnostic']) && 'status' in result && result.status === 'unsupported' && typeof result.diagnostic === 'string') {
    size = Buffer.byteLength(result.diagnostic)
  } else throw invalidReply()
  if (size > job.budget.maxOutputBytes) throw outputLimit()
  return { ok: true, result }
}

// The executable and the fixed format/mode tokens are package-owned. Variable
// filenames use UTF-8 JSON. Results carry variable text as unescaped UTF-8 data.
export function encodeRequest({ job, wasm, maxRssBytes }: Request) {
  checkJob(job)
  const common = { kind: job.kind, budget: effectiveBudget(job.budget), maxRssBytes, inputBytes: job.input.length }
  const parts = [wasm, job.input]
  if (job.kind === 'math') return encodeFrame({ ...common, mode: job.mode }, parts, wasm.length + job.budget.maxInputBytes)
  const files = Array.from(job.files, ([name, bytes]) => { parts.push(bytes); return [name, bytes.length] })
  return encodeFrame({ ...common, format: job.format, reference: job.reference, files }, parts, wasm.length + job.budget.maxInputBytes)
}
export function decodeRequest(frame: ReceivedFrame, wasmBytes: number): Request {
  const meta = frame.metadata
  if (!meta || typeof meta !== 'object' || !('budget' in meta) || !('maxRssBytes' in meta) ||
      typeof meta.maxRssBytes !== 'number' || !positive(meta.maxRssBytes) || !('inputBytes' in meta)) throw invalidReply()
  const budget = effectiveBudget(meta.budget as PandocJob['budget'])
  if (frame.data.length - wasmBytes > budget.maxInputBytes) throw outputLimit()
  let offset = 0
  function take(size: unknown) {
    if (typeof size !== 'number' || !Number.isSafeInteger(size) || size < 0 || size > frame.data.length - offset) throw invalidReply()
    const bytes = frame.data.subarray(offset, offset + size)
    offset += size
    return bytes
  }
  const wasm = take(wasmBytes), input = take(meta.inputBytes)
  let job: PandocJob
  const shared = ['kind','budget','maxRssBytes','inputBytes']
  if ('kind' in meta && meta.kind === 'math' && exactFields(meta, [...shared,'mode']) && 'mode' in meta && (meta.mode === 'inline' || meta.mode === 'display')) {
    job = { kind:'math', mode:meta.mode, budget, input }
  } else if ('kind' in meta && meta.kind === 'export' && 'format' in meta && typeof meta.format === 'string' &&
             Object.hasOwn(writerMimeTypes, meta.format) && 'files' in meta && Array.isArray(meta.files)) {
    const fields = [...shared,'format','files']
    if ('reference' in meta) fields.push('reference')
    if (!exactFields(meta, fields)) throw invalidReply()
    const files = new Map<string, Uint8Array>()
    if (meta.files.length > budget.maxFiles) throw outputLimit()
    for (const row of meta.files) {
      if (!Array.isArray(row) || row.length !== 2 || typeof row[0] !== 'string' || files.has(row[0])) throw invalidReply()
      files.set(row[0], take(row[1]))
    }
    const reference = 'reference' in meta ? meta.reference : undefined
    if (reference !== undefined && typeof reference !== 'string') throw invalidReply()
    job = { kind:'export', format:meta.format as keyof typeof writerMimeTypes, budget, input, reference, files }
  } else throw invalidReply()
  if (offset !== frame.data.length) throw invalidReply()
  checkJob(job)
  return { job, wasm, maxRssBytes:meta.maxRssBytes }
}
// Both outgoing frames share the same allowance. The final RSS is known only
// after writing the outcome, so reserve its largest possible safe integer frame.
const outcomeControl = controlBytes - encodeFrame({ peakRssBytes:Number.MAX_SAFE_INTEGER }, [], 0).byteLength
export function encodeFailure(error: Output.Diagnostic) {
  try { return encodeFrame({ error }, [], 0, outcomeControl) }
  catch { return encodeFrame({ error:outputLimit().diagnostic }, [], 0, outcomeControl) }
}
export function encodeOutcome(message: Outcome, job: PandocJob) {
  const outcome = checkOutcome(message, job)
  if (!outcome.ok) return encodeFailure(outcome.error)
  const result = outcome.result, cap = job.budget.maxOutputBytes
  if ('bytes' in result) return encodeFrame({ kind:'export', bytes:result.bytes.length, mimeType:result.mimeType, runtimeVersion:result.runtimeVersion },
    [result.bytes, Buffer.from(result.stderr)], cap, outcomeControl)
  if (result.status === 'converted') return encodeFrame({ kind:'converted', runtimeVersion:result.runtimeVersion, converter:result.converter }, [Buffer.from(result.tex)], cap, outcomeControl)
  return encodeFrame({ kind:'unsupported' }, [Buffer.from(result.diagnostic)], cap, outcomeControl)
}
export function decodeOutcome({ metadata, data }: ReceivedFrame, job: PandocJob): Outcome {
  if (!metadata || typeof metadata !== 'object') throw invalidReply()
  if ('error' in metadata && exactFields(metadata, ['error']) && !data.length) return checkOutcome({ ok:false, error:metadata.error }, job)
  const utf8 = new TextDecoder('utf-8', { fatal:true, ignoreBOM:true })
  let result: unknown
  if ('kind' in metadata && metadata.kind === 'export' && exactFields(metadata, ['kind','bytes','mimeType','runtimeVersion']) &&
      'bytes' in metadata && typeof metadata.bytes === 'number' && Number.isSafeInteger(metadata.bytes) && metadata.bytes >= 0 && metadata.bytes <= data.length &&
      'mimeType' in metadata && 'runtimeVersion' in metadata) {
    result = { bytes:data.subarray(0, metadata.bytes), stderr:utf8.decode(data.subarray(metadata.bytes)), mimeType:metadata.mimeType, runtimeVersion:metadata.runtimeVersion }
  } else if ('kind' in metadata && metadata.kind === 'converted' && exactFields(metadata, ['kind','runtimeVersion','converter']) && 'runtimeVersion' in metadata && 'converter' in metadata) {
    result = { status:'converted', tex:utf8.decode(data), converter:metadata.converter, runtimeVersion:metadata.runtimeVersion }
  } else if ('kind' in metadata && metadata.kind === 'unsupported' && exactFields(metadata, ['kind'])) {
    result = { status:'unsupported', diagnostic:utf8.decode(data) }
  } else throw invalidReply()
  return checkOutcome({ ok:true, result }, job)
}
