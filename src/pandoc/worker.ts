import { classified, failure } from './error.js'
import type { PandocReply, PandocRequest } from './protocol.js'
import { createRuntimeBudget } from '../runtime-accounting.js'
import { writerResultBytes } from './types.js'
import { fitsControl } from '../wasm/response.js'
import { createPandocRuntime } from './runtime.js'

let runtime: Awaited<ReturnType<typeof createPandocRuntime>> | undefined
self.onmessage = async ({ data }: MessageEvent<PandocRequest>) => {
  let meter: ReturnType<typeof createRuntimeBudget> | undefined
  const usage = (live: number) => data.allocationBytes === undefined ? {} : { allocationUse: { peak: meter?.peakBytes ?? 0, live } }
  try {
    if (data.allocationBytes !== undefined) {
      if (!data.allocationBytes) throw failure('limit_exceeded', 'pandoc.worker', 'No shared writer capacity')
      meter = createRuntimeBudget(data.allocationBytes)
    }
    if (data.wasm) {
      try { runtime = await createPandocRuntime(data.wasm, data.maxHeapBytes, meter) }
      catch (error) { throw classified(error, 'conversion_failed', 'pandoc.load', 'pandoc.wasm') }
    }
    if (!runtime) throw failure('resource_missing', 'pandoc.load', 'Missing verified Pandoc runtime', 'pandoc.wasm')
    const result = runtime(data.job, meter)
    self.postMessage({ id: data.id, ok: true, ...usage(writerResultBytes(result)), result } satisfies PandocReply, {
      transfer: 'bytes' in result ? [result.bytes.buffer as ArrayBuffer] : [],
    })
  } catch (error) {
    let diagnostic = classified(error, 'worker_failed', 'pandoc.worker').diagnostic
    if (meter && !fitsControl(diagnostic)) diagnostic = failure('limit_exceeded', 'pandoc.worker', 'Writer diagnostic exceeds control capacity').diagnostic
    self.postMessage({ id: data.id, ok: false, ...usage(0), error: diagnostic } satisfies PandocReply)
  }
}
