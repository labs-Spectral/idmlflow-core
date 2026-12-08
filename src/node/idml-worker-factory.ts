import { openAsBlob } from 'node:fs'
import { Worker, parentPort, workerData, type Transferable as NodeTransferable } from 'node:worker_threads'
import type { WorkerPort } from '../client.js'
import { installIdmlWorker } from '../worker/runtime.js'
import manifest from '../wasm/asset-manifest.json' with { type: 'json' }
import { defaultIdmlWasmUrl } from '../wasm/url.js'

const entry = 'idmlflow.node.idml-worker.v1'
if (parentPort && workerData === entry) {
  const channel = parentPort
  installIdmlWorker({
    postMessage: message => channel.postMessage(message),
    addEventListener: (_, receive) => channel.on('message', data => receive(new MessageEvent('message', { data }))),
  }, { wasmBytes: async () => {
    const blob = await openAsBlob(defaultIdmlWasmUrl)
    if (blob.size !== manifest.files['idmlflow_bg.wasm'].bytes) throw new Error('IDML WASM size differs from manifest')
    return new Uint8Array(await blob.arrayBuffer()) // loadIdmlWasm verifies SHA-256
  } })
}

export function createNodeIdmlWorkerFactory(): () => WorkerPort {
  return () => {
    const thread = new Worker(new URL('./idml-worker-factory.js', import.meta.url), { workerData: entry, execArgv: [] })
    const events = new EventTarget()
    let terminating = false
    thread.on('message', data => events.dispatchEvent(new MessageEvent('message', { data })))
    thread.on('messageerror', () => events.dispatchEvent(new Event('messageerror')))
    thread.on('error', () => events.dispatchEvent(new Event('error')))
    thread.on('exit', () => { if (!terminating) events.dispatchEvent(new Event('error')) })
    return Object.assign(events, {
      postMessage(message: unknown, transfer?: Transferable[]) { thread.postMessage(message, transfer as NodeTransferable[]) },
      async terminate() { terminating = true; await thread.terminate() },
    })
  }
}
