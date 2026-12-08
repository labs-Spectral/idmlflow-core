import type { DocumentId, EngineError, OperationOutput, Output, ResourceNeed, operationNames } from '../generated/contracts.js'
import type { ExtensionReceipt, ModuleInputs } from './extensions.js'

import type { ResponseUse } from '../wasm/response.js'

export type Operation = (typeof operationNames)[number]
export interface Envelope {
  protocolVersion: 1
  sessionId: string
  requestId: number
  jobId: number
  generation: number
}
export type Run = Envelope & { kind: 'run', operation: Operation, args: unknown[], wasmAssetUrl?: string, maxHeapBytes?: number, moduleInputs?: ModuleInputs, resourceHost?: boolean }
export type ResourceReply = { bytes: Uint8Array<ArrayBuffer> } | { error: EngineError }
export type WorkerRequest = { responseBytes?: number } & (Run | (Envelope & { kind: 'resourceReply', checkpoint: number, supply: ResourceReply }) | (Envelope & { kind: 'continue', checkpoint: number }))
export interface Progress { phase: string }
export type SdkOutput<T> = OperationOutput<T> & { extensions?: ExtensionReceipt[] }
export type WorkerResponse = Envelope & { responseUse?: ResponseUse } & (
  | { kind: 'resourceRead', checkpoint: number, document: DocumentId, need: ResourceNeed }
  | { kind: 'resourceConsumed', checkpoint: number }
  | { kind: 'progress', checkpoint: number, progress: Progress }
  | { kind: 'result', output: SdkOutput<unknown> }
  | { kind: 'error', error: EngineError, fatal?: boolean }
)

export function envelope({ protocolVersion, sessionId, requestId, jobId, generation }: Envelope): Envelope {
  return { protocolVersion, sessionId, requestId, jobId, generation }
}
export function sameJob(a: Envelope, b: Envelope): boolean {
  return a.protocolVersion === b.protocolVersion && a.sessionId === b.sessionId && a.jobId === b.jobId
    && a.requestId === b.requestId && a.generation === b.generation
}
export function failure(code: string, message: string, phase = 'worker'): Output.Diagnostic {
  return { code, phase, severity: 'error', message, part: null, locator: null }
}
