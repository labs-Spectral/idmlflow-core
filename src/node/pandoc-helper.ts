// stdin/stdout carry one bounded versioned JSON exchange. The supervisor keeps the
// private session's lifetime descriptor open in this process and each Pandoc child.
import { readRequest, handleRequest } from './collection.js'
import { classified } from '../pandoc/error.js'

const [maxIn, maxOut, witnessFd] = process.argv.slice(2).map(Number)
const controller = new AbortController()
process.on('SIGTERM', () => controller.abort())
try {
  if (Number(process.versions.node.split('.')[0]) < 22) throw new Error('Native conversion requires Node >=22')
  if (![maxIn, maxOut, witnessFd].every((n) => Number.isSafeInteger(n) && n > 0) || witnessFd < 3)
    throw new Error('Invalid native helper bounds')
  const value = await handleRequest(await readRequest(process.stdin, maxIn), controller.signal, witnessFd)
  controller.signal.throwIfAborted()
  const response = JSON.stringify({ version: 1, value })
  if (Buffer.byteLength(response) > maxOut) throw new Error('Native helper response byte limit')
  process.stdout.write(response)
} catch (error) {
  const diagnostic = classified(
    error,
    controller.signal.aborted ? 'cancelled' : 'worker_failed',
    'pandoc.worker',
  ).diagnostic
  const reply = JSON.stringify({ version: 1, error: diagnostic })
  if (Buffer.byteLength(reply) <= maxOut) process.stdout.write(reply)
  process.exitCode = 1
}
