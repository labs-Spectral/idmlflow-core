import { createWriteStream } from 'node:fs'
import { readFrames, writeFrame } from '../../../dist/node/pandoc-frames.js'
import { decodeRequest, encodeOutcome } from '../../../dist/node/pandoc-protocol.js'

const output = createWriteStream('', { fd:3 })
let incoming = 0
process.stdin.on('data', bytes => { incoming += bytes.length })
for await (const frame of readFrames(process.stdin, 120000)) {
  const { job } = decodeRequest(frame, 1)
  const text = new TextDecoder().decode(job.input), part = [...job.files.keys()][0]
  const outcome = process.argv[2] === 'diagnostic'
    ? { ok:false, error:{ code:'conversion_failed', phase:'pandoc.export', message:text, part, severity:'error', locator:null } }
    : { ok:true, result:{ bytes:Uint8Array.of(1), mimeType:'text/markdown', runtimeVersion:'3.9', stderr:text } }
  const reply = encodeOutcome(outcome, job)
  await writeFrame(output, reply)
  process.stdout.write(JSON.stringify({ incoming, outgoing:reply.byteLength }))
}
output.end()
