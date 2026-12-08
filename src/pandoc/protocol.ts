import type { Output } from '../generated/contracts.js'
import type { PandocJob } from './request.js'
import type { MathMlConversionResult, PandocAstResult } from './types.js'

export type PandocRequest = { id: number; allocationBytes?: number; job: PandocJob; wasm?: Uint8Array; maxHeapBytes?: number }
export type PandocReply = { allocationUse?: { peak: number, live: number } } & (
  | { id: number; ok: true; result: PandocAstResult | MathMlConversionResult }
  | { id: number; ok: false; error: Output.Diagnostic })
