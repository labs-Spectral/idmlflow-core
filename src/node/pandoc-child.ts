import { createWriteStream } from 'node:fs'
import manifest from '../pandoc/asset-manifest.json' with { type:'json' }
import { createPandocRuntime } from '../pandoc/runtime.js'
import { classified, failure } from '../pandoc/error.js'
import { encodeFrame, readFrames, writeFrame, type Frame } from './pandoc-frames.js'
import { decodeRequest, encodeOutcome, encodeFailure, invalidReply, positive, rssLimit, type Request } from './pandoc-protocol.js'

function peak() {
  const current = process.memoryUsage.rss(), highWater = process.resourceUsage().maxRSS * 1024
  if (!positive(current) || !positive(highWater)) throw failure('worker_failed', 'pandoc.worker', 'Missing Pandoc child RSS telemetry')
  return Math.max(current, highWater)
}
const output = createWriteStream('', { fd:3 })
output.on('error', () => { process.exitCode = 1 })
try {
  let reply: Frame
  try {
    const maxInputBytes = Number(process.argv[2])
    if (!positive(maxInputBytes)) throw invalidReply()
    let request: Request | undefined
    for await (const frame of readFrames(process.stdin, manifest.wasm.bytes + maxInputBytes)) {
      if (request) throw invalidReply()
      request = decodeRequest(frame, manifest.wasm.bytes)
      if (request.job.budget.maxInputBytes !== maxInputBytes) throw invalidReply()
    }
    if (!request) throw invalidReply()
    if (peak() > request.maxRssBytes) throw rssLimit()
    const runtime = await createPandocRuntime(request.wasm).catch(e => { throw classified(e, 'conversion_failed', 'pandoc.load', 'pandoc.wasm') })
    if (peak() > request.maxRssBytes) throw rssLimit()
    reply = encodeOutcome({ ok:true, result:runtime(request.job) }, request.job)
  } catch (error) {
    const diagnostic = classified(error, 'worker_failed', 'pandoc.worker').diagnostic
    reply = encodeFailure(diagnostic)
  }
  await writeFrame(output, reply)
  await writeFrame(output, encodeFrame({ peakRssBytes:peak() }, [], 0))
} catch { process.exitCode = 1 }
finally { output.end() }
