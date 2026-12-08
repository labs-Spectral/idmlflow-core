import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import type { WorkerRequest, WorkerResponse } from '../../src/worker/protocol.js'
import type { WorkerPort } from '../../src/client.js'

export const bytes = new Uint8Array(execFileSync('python3', ['tests/fixtures/synthetic/package/generate.py', 'basic']))
export const wasm = new Uint8Array(readFileSync('wasm/idmlflow_bg.wasm'))
export const limits = {
  maxPackageBytes: 8192, maxEntries: 16, maxPartBytes: 4096, maxExpandedBytes: 8192,
  maxXmlDepth: 16, maxXmlNodes: 64, maxXmlTextBytes: 4096,
  maxMediaCacheBytes: 8192, maxArtifactBytes: 1_048_576,
}
export const input = { bytes, limits, manifest: [] }

// Structured-clone both directions. A test can withhold delivery while the host remains runnable.
export class TestWorker extends EventTarget implements WorkerPort {
  readonly scope = new EventTarget()
  terminated = 0
  readonly requests: WorkerRequest[] = []
  deliver = (message: WorkerResponse) => this.dispatchEvent(new MessageEvent('message', { data: message }))
  readonly workerScope = {
    addEventListener: (type: 'message', listener: (event: MessageEvent<WorkerRequest>) => void) =>
      this.scope.addEventListener(type, listener as EventListener),
    postMessage: (message: WorkerResponse) => {
      const copy = structuredClone(message)
      queueMicrotask(() => this.deliver(copy))
    },
  }
  postMessage(message: WorkerRequest, transfer: Transferable[] = []) {
    const copy = structuredClone(message, { transfer })
    this.requests.push(copy)
    queueMicrotask(() => this.scope.dispatchEvent(new MessageEvent('message', { data: copy })))
  }
  terminate() { this.terminated++ }
}
