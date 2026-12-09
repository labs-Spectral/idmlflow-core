import { parentPort } from 'node:worker_threads'
import { installImageWorker } from '../images/runtime.js'

if (!parentPort) throw new Error('Image worker requires a parent port')
const channel = parentPort
installImageWorker({
  post: (message, transfer) => channel.postMessage(message, transfer),
  receive: callback => channel.on('message', callback),
})
