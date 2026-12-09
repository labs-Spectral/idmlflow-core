import type { ImageWorkerReply, ImageWorkerRequest } from './protocol.js'
import { installImageWorker } from './runtime.js'

const scope = globalThis as unknown as {
  postMessage(message: ImageWorkerReply, transfer?: ArrayBuffer[]): void
  addEventListener(type: 'message', receive: (event: MessageEvent<ImageWorkerRequest>) => void): void
}
installImageWorker({
  post: (message, transfer) => scope.postMessage(message, transfer),
  receive: callback => scope.addEventListener('message', event => callback(event.data)),
})
