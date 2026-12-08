import { createWriteStream } from 'node:fs'
import { encodeFrame, readFrames, writeFrame } from '../../../dist/node/pandoc-frames.js'

// The optional separate IPC channel belongs only to the exit-race fixture.
const mode = process.argv[2], output = createWriteStream('', { fd:3 })
for await (const _ of readFrames(process.stdin, 0)) { /* wait for a complete request */ }
if (mode === 'stdio') { process.stdout.write('é'); process.stderr.write('é') }
if (mode === 'nonzero') process.exitCode = 7
const metadata = { kind:'export', bytes:1, mimeType:'text/markdown', runtimeVersion:'3.9' }
if (mode === 'unexpected') metadata.surprise = 'unexpected field'
const result = encodeFrame(metadata, [Uint8Array.of(120), Buffer.from(mode === 'oversized' ? 'éé' : '')], 5)
await writeFrame(output, result)
if (mode !== 'missing-peak') {
  const peakRssBytes = mode === 'peak' ? Number.MAX_SAFE_INTEGER : process.resourceUsage().maxRSS * 1024
  await writeFrame(output, encodeFrame({ peakRssBytes }, [], 0))
  if (mode === 'extra') await writeFrame(output, encodeFrame({ peakRssBytes }, [], 0))
}
if (mode === 'truncated') output.write(Uint8Array.of(0,0,0))
output.end()
if (mode === 'exit-race') {
  process.once('message', () => process.disconnect())
  process.send({ terminal:true })
} else {
  process.disconnect()
  if (mode === 'stall') setInterval(() => {}, 1000)
}
