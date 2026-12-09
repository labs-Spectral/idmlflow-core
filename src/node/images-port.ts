import { Worker } from 'node:worker_threads'
import { createImageConversionPort } from '../images/port.js'
import type { ImageWorker, ImageWorkerRequest } from '../images/protocol.js'
import type { ImageConversionConfig, ImageConversionPort } from '../images/types.js'

function createWorker(): ImageWorker {
  const worker = new Worker(new URL('./images.worker.js', import.meta.url), { execArgv: [] })
  const events = new EventTarget()
  let stopping = false
  worker.on('message', data => events.dispatchEvent(new MessageEvent('message', { data })))
  worker.on('messageerror', () => events.dispatchEvent(new Event('messageerror')))
  worker.on('error', () => events.dispatchEvent(new Event('error')))
  worker.on('exit', () => { if (!stopping) events.dispatchEvent(new Event('error')) })
  return Object.assign(events, {
    postMessage(message: ImageWorkerRequest, transfer: ArrayBuffer[]) { worker.postMessage(message, transfer) },
    async terminate() { stopping = true; await worker.terminate() },
  })
}

/** Starts a worker thread only after an eligible TIFF and the injected asset are verified. */
export function createNodeImageConversionPort(config: ImageConversionConfig): ImageConversionPort {
  return createImageConversionPort(config, createWorker)
}
