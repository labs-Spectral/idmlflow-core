import { spawn, type ChildProcess } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import type { Readable } from 'node:stream'
import { readFrames, writeFrame } from './pandoc-frames.js'
import { cancelled, classified, failure, PandocError } from '../pandoc/error.js'
import { decodeOutcome, encodeRequest, controlBytes, invalidReply, outputLimit, positive, rssLimit, timeout, type Request, type Outcome, type Result } from './pandoc-protocol.js'

const intervalMs = 25
const telemetry = () => failure('worker_failed', 'pandoc.worker', 'Owned child RSS telemetry unavailable')
// The native collection keeps fd4 live in every owned process, including the
// short-lived sampler. Node waits for both the process and its pipes to close.
function darwinRss(pid: number, witnessFd?: number): Promise<string | undefined> {
  return new Promise((resolve, reject) => {
    const child = spawn('/bin/ps', ['-p', String(pid), '-o', 'pid=', '-o', 'ppid=', '-o', 'rss='], {
      env: { LC_ALL: 'C' }, timeout: 1000, killSignal: 'SIGKILL',
      stdio: ['ignore', 'pipe', 'pipe', ...(witnessFd === undefined ? [] : ['ignore' as const, witnessFd])],
    })
    let size = 0, stdout = '', stderr = '', failure: Error | undefined
    const fail = (error: Error) => {
      failure ??= error
      if (child.pid && child.exitCode === null && child.signalCode === null) child.kill('SIGKILL')
    }
    for (const stream of [child.stdout!, child.stderr!]) {
      stream.on('error', fail)
      stream.on('data', (chunk: Buffer) => {
        size += chunk.length
        if (size > 1024) { fail(telemetry()); return }
        if (stream === child.stdout) stdout += chunk.toString('ascii')
        else stderr += chunk.toString('ascii')
      })
    }
    child.on('error', error => { failure ??= error })
    child.once('close', (code, signal) => {
      if (failure) reject(failure)
      else if (code === 1 && !signal && !stdout.trim() && !stderr.trim()) resolve(undefined)
      else if (code !== 0 || signal || stderr.trim()) reject(telemetry())
      else resolve(stdout)
    })
  })
}
export function linuxOwnedRss(pid: number, status: string): number | undefined {
  const field = (name: string, unit = '') => Number(new RegExp(`^${name}:\\s+(\\d+)${unit}$`, 'm').exec(status)?.[1])
  if (field('Pid') !== pid || field('PPid') !== process.pid) throw telemetry()
  if (/^State:\s+[ZX]\b/m.test(status)) return
  // Linux can drop the whole memory map while status still reports R, before
  // the zombie transition. A partial or malformed live memory record fails.
  if (/^State:[ \t]+R\b/m.test(status) && !/^(?:Vm\w*|Rss\w*):/m.test(status)) return
  const measured = Math.max(field('VmRSS', ' kB'), field('VmHWM', ' kB')) * 1024
  if (measured === 0) return
  if (!positive(measured)) throw telemetry()
  return measured
}

// Only the supervisor may accept an absent sample after observing the child's exit.
export async function sampleOwnedRss(pid: number, witnessFd?: number): Promise<number | undefined> {
  if (process.platform === 'linux') {
    let status: string
    try { status = await readFile(`/proc/${pid}/status`, 'utf8') }
    catch (error) {
      const code = (error as NodeJS.ErrnoException).code
      if (code === 'ENOENT' || code === 'ESRCH') return
      throw error
    }
    return linuxOwnedRss(pid, status)
  }
  if (process.platform !== 'darwin') throw telemetry()
  const output = await darwinRss(pid, witnessFd)
  if (output === undefined) return
  const match = /^(\d+)\s+(\d+)\s+(\d+)$/.exec(output.trim())
  if (!match || Number(match[1]) !== pid || Number(match[2]) !== process.pid) throw telemetry()
  const measured = Number(match[3]) * 1024
  if (measured === 0) return // macOS can still list the PID while reaping it
  if (!positive(measured)) throw telemetry()
  return measured
}

/** Own exactly one freshly forked process. `close` and sampler completion are the join. */
export async function supervise(child: ChildProcess, request: Request, signal: AbortSignal, deadline: number,
  readRss: typeof sampleOwnedRss = sampleOwnedRss, sourceSignal?: AbortSignal): Promise<Result> {
  let stopped: unknown, closed = false, exited = false, sent = false, sampled = false
  let outcome: Outcome | undefined, peak: number | undefined
  let nextSample: NodeJS.Timeout | undefined, timer: NodeJS.Timeout | undefined, sampling: Promise<void> | undefined
  const joined = new Promise<void>(resolve => child.once('close', () => { closed = true; resolve() }))
  function stop(reason: unknown) {
    if (stopped !== undefined) return
    stopped = reason
    // exitCode/signalCode prevent signalling a PID after our child has exited.
    if (child.pid && !exited && !closed && child.exitCode === null && child.signalCode === null) child.kill('SIGKILL')
  }
  const abort = () => stop(signal.reason ?? cancelled())
  function checkDeadline() {
    const remaining = deadline - performance.now()
    if (remaining <= 0) stop(timeout())
    else timer = setTimeout(checkDeadline, Math.min(Math.ceil(remaining), 2_147_483_647))
  }
  function ioError(error: unknown) { stop(classified(error, 'worker_failed', 'pandoc.worker')) }
  child.once('exit', () => { exited = true })
  child.on('error', ioError)
  let stdioBytes = 0
  for (const stream of [child.stdout!, child.stderr!]) {
    stream.on('error', ioError)
    stream.on('data', (data: Buffer) => {
      stdioBytes += data.length
      if (stdioBytes > Math.min(controlBytes, request.job.budget.maxOutputBytes)) stop(outputLimit())
    })
  }
  child.stdin!.on('error', ioError)
  async function receive() {
    for await (const frame of readFrames(child.stdio[3] as Readable, request.job.budget.maxOutputBytes, 2)) {
      if (stopped !== undefined) return
      if (!outcome) {
        outcome = decodeOutcome(frame, request.job)
        if (!outcome.ok) { stop(new PandocError(outcome.error)); return }
      } else {
        const message = frame.metadata
        if (frame.data.length || !message || typeof message !== 'object' || Object.keys(message).length !== 1 || !('peakRssBytes' in message) || peak !== undefined) throw invalidReply()
        const value = message.peakRssBytes
        if (typeof value !== 'number' || !positive(value)) throw telemetry()
        peak = value
        if (peak > request.maxRssBytes) { stop(rssLimit()); return }
      }
    }
    if (stopped === undefined && (!outcome?.ok || peak === undefined)) throw invalidReply()
  }
  const receiving = receive().catch(ioError)
  let sending: Promise<void> | undefined
  async function send() {
    const frame = encodeRequest(request)
    if (signal.aborted || sourceSignal?.aborted) { abort(); return }
    await writeFrame(child.stdin!, frame)
    child.stdin!.end()
  }
  async function sample() {
    try {
      const bytes = await readRss(child.pid!)
      if (stopped !== undefined) return
      if (bytes === undefined && sampled && !exited && !closed) {
        // ps/proc can observe the dying process before Node dispatches its exit.
        // Require the actual exit within one interval; a live unmeasurable child fails.
        let expiry: NodeJS.Timeout | undefined
        try { await Promise.race([joined, new Promise<void>(done => { expiry = setTimeout(done, intervalMs) })]) }
        finally { clearTimeout(expiry) }
      }
      if (bytes === undefined && (exited || closed)) return
      if (bytes === undefined || !positive(bytes)) throw telemetry()
      if (bytes > request.maxRssBytes) { stop(rssLimit()); return }
      sampled = true
      if (exited || closed) return
      if (!sent) {
        sent = true
        sending = send().catch(ioError)
      }
      nextSample = setTimeout(startSample, intervalMs)
    } catch (error) { stop(failure('worker_failed', 'pandoc.worker', 'Owned child RSS telemetry failed: ' + String(error))) }
  }
  function startSample() { if (!closed && !exited && stopped === undefined) sampling = sample() }
  child.once('spawn', startSample)
  signal.addEventListener('abort', abort, { once: true })
  try {
    if (signal.aborted || sourceSignal?.aborted) abort()
    checkDeadline()
    await joined
    clearTimeout(nextSample)
    await Promise.all([sampling, sending, receiving])
    if (signal.aborted || sourceSignal?.aborted) abort()
    if (performance.now() >= deadline) stop(timeout())
    if (stopped !== undefined) throw stopped
    if (!exited || child.exitCode !== 0 || child.signalCode !== null) throw failure('worker_failed', 'pandoc.worker', 'Pandoc child exited abnormally')
    if (!sampled || peak === undefined) throw telemetry()
    if (!outcome?.ok) throw invalidReply()
    // The binary frame can also contain stderr. Hand out only the artifact.
    const result = outcome.result
    return 'bytes' in result ? { ...result, bytes: new Uint8Array(result.bytes) } : result
  } finally {
    clearTimeout(nextSample); clearTimeout(timer)
    signal.removeEventListener('abort', abort)
  }
}
