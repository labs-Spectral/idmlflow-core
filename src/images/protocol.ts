import type { ImageDerivativeRefusalReason, Output } from '../generated/contracts.js'
import type { ImageConversionLimits } from './types.js'

export interface ImageWorkerRequest {
  id: number
  bytes: Uint8Array<ArrayBuffer>
  limits: Required<ImageConversionLimits>
  psd?: { composite: Output.PsdComposite; width: number; height: number }
  wasm?: Uint8Array<ArrayBuffer>
}

export type ImageWorkerReply =
  | { id: number; ok: true; bytes: Uint8Array<ArrayBuffer>; width: number; height: number }
  | { id: number; ok: false; message: string; refusal?: ImageDerivativeRefusalReason }

export interface ImageWorker extends Pick<EventTarget, 'addEventListener' | 'removeEventListener'> {
  postMessage(message: ImageWorkerRequest, transfer: ArrayBuffer[]): void
  terminate(): void | Promise<void>
}

export interface ImageWorkerEndpoint {
  post(reply: ImageWorkerReply, transfer?: ArrayBuffer[]): void
  receive(callback: (request: ImageWorkerRequest) => void): void
}
