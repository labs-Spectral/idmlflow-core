import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { open } from 'node:fs/promises'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import manifest from '../pandoc/asset-manifest.json' with { type: 'json' }
import { effectiveBudget } from '../pandoc/budget.js'
import { cancelled, classified, failure, PandocError } from '../pandoc/error.js'
import type { PandocAstPort } from '../pandoc/port.js'
import { prepareExport, prepareMath, type PandocJob } from '../pandoc/request.js'
import type { MathMlConversionResult, PandocAstBudget, PandocAstResult } from '../pandoc/types.js'
import { checkJob, positive, timeout, type Result } from './pandoc-protocol.js'
import { sampleOwnedRss, supervise } from './pandoc-supervisor.js'

export type NodePandocBudget = PandocAstBudget & { maxRssBytes: number }
type Config = { budget: NodePandocBudget; timeoutMs: number; pandocWasmPath: string }
export async function readPinnedWasm(path: string, pin: { bytes: number; sha256: string }, name: string, check: () => void,
  phase: 'pandoc.load' | 'image.load' = 'pandoc.load') {
  const file = await open(path, constants.O_RDONLY | constants.O_NONBLOCK)
  const mismatch = () => failure('asset_integrity', phase, name + ' differs from manifest', name)
  try {
    const stat = await file.stat()
    if (!stat.isFile() || stat.size !== pin.bytes) throw mismatch()
    check()
    const bytes = new Uint8Array(pin.bytes)
    let filled = 0
    while (filled < bytes.length) {
      const { bytesRead } = await file.read(bytes, filled, Math.min(1024 * 1024, bytes.length - filled), null)
      check()
      if (!bytesRead) throw mismatch()
      filled += bytesRead
    }
    if ((await file.read(new Uint8Array(1))).bytesRead || createHash('sha256').update(bytes).digest('hex') !== pin.sha256) throw mismatch()
    return bytes
  } finally { await file.close() }
}

export function createNodePandocAstPort(config: Config): PandocAstPort {
  return createSupervisedPort(config)
}

// Internal native-helper witness. Only the private helper inherits this descriptor.
export function createSupervisedPort(config: Config, witnessFd?: number): PandocAstPort {
  const host = effectiveBudget(config?.budget)
  const budget = Object.freeze({ ...host, maxRssBytes: config.budget.maxRssBytes })
  const { timeoutMs, pandocWasmPath } = config
  if (!positive(budget.maxRssBytes) || !Number.isFinite(timeoutMs) || timeoutMs <= 0 || typeof pandocWasmPath !== 'string' || !pandocWasmPath.length) {
    throw failure('invalid_contract', 'pandoc.load', 'Expected a local Pandoc path and positive RSS and time limits')
  }
  const asset = resolve(pandocWasmPath)
  const waiting = new Set<() => void>()
  const cancellations = new Set<() => void>()
  let active: Promise<void> | undefined
  let disposed = false
  function pump() {
    if (!disposed && !active) waiting.values().next().value?.()
  }
  function checkOpen(signal?: AbortSignal, part?: string) {
    if (disposed) throw failure('port_disposed', 'pandoc.worker', 'Pandoc port disposed')
    if (signal !== undefined && (typeof signal?.addEventListener !== 'function' || typeof signal.removeEventListener !== 'function')) {
      throw failure('invalid_contract', 'pandoc.worker', 'Expected an AbortSignal', part)
    }
    if (signal?.aborted) throw cancelled(part)
  }
  function run(job: PandocJob, signal: AbortSignal | undefined, part: string | undefined, deadline: number) {
    checkOpen(signal, part)
    checkJob(job)
    const observed = signal && AbortSignal.any([signal])
    const controller = new AbortController()
    const abort = () => controller.abort(cancelled(part))
    cancellations.add(abort)
    function check() {
      if (signal?.aborted) throw cancelled(part)
      controller.signal.throwIfAborted()
      if (performance.now() >= deadline) throw timeout()
    }
    async function work(): Promise<Result> {
      check()
      let wasm: Uint8Array
      try { wasm = await readPinnedWasm(asset, manifest.wasm, 'pandoc.wasm', check) }
      catch (e) { check(); throw classified(e, 'resource_missing', 'pandoc.load', 'pandoc.wasm') }
      check()
      const entry = fileURLToPath(new URL('./pandoc-child.js', import.meta.url))
      const child = spawn(process.execPath, [entry, String(job.budget.maxInputBytes)], {
        stdio: ['pipe', 'pipe', 'pipe', 'pipe', ...(witnessFd === undefined ? [] : [witnessFd])], detached: false, env: {},
      })
      return supervise(child, { job, wasm, maxRssBytes: budget.maxRssBytes }, controller.signal, deadline, pid => sampleOwnedRss(pid, witnessFd), signal)
    }
    // Take ownership of the prepared request now. A queued cancellation drops
    // that snapshot immediately without overtaking or signalling an active job.
    return new Promise<Result>((accept, reject) => {
      function cleanup() {
        cancellations.delete(abort)
        controller.signal.removeEventListener('abort', cancelQueued)
        observed?.removeEventListener('abort', abort)
      }
      function cancelQueued() {
        if (!waiting.delete(start)) return
        cleanup(); reject(controller.signal.reason)
      }
      function start() {
        waiting.delete(start)
        active = work().then(result => { check(); accept(result) }).catch(error => {
          if (part !== undefined && error instanceof PandocError && error.diagnostic.part === null) reject(new PandocError({ ...error.diagnostic, part }))
          else reject(error)
        }).finally(() => { cleanup(); active = undefined; pump() })
      }
      waiting.add(start)
      observed?.addEventListener('abort', abort, { once: true })
      controller.signal.addEventListener('abort', cancelQueued, { once: true })
      pump()
    })
  }
  return {
    budget,
    executionLimits: Object.freeze({ maxRssBytes: budget.maxRssBytes, timeoutMs }),
    async exportAst(ast, format, options) {
      const deadline = performance.now() + timeoutMs, signal = options?.signal
      checkOpen(signal)
      let job: ReturnType<typeof prepareExport>
      try { job = prepareExport(ast, format, options, budget) }
      catch (e) { throw classified(e, 'invalid_contract', 'pandoc.validate') }
      return await run(job, signal, undefined, deadline) as PandocAstResult
    },
    async convertMathMl(input, signal) {
      const deadline = performance.now() + timeoutMs
      checkOpen(signal, input?.sourceId)
      let prepared: Awaited<ReturnType<typeof prepareMath>>
      try { prepared = await prepareMath(input, host) }
      catch (error) { throw classified(error, 'invalid_contract', 'pandoc.math') }
      const { sourceId, ...job } = prepared
      return await run(job, signal, sourceId, deadline) as MathMlConversionResult
    },
    async dispose() {
      disposed = true
      for (const cancel of cancellations) cancel()
      await active
    },
  }
}
