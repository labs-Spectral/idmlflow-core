import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import type { PandocAstBudget, MathMlConversionInput, MathMlConversionResult, PandocAstFormat, PandocAstOptions, PandocAstResult, PandocDocument } from './types.js'

/** Optional handoff for the standalone browser transport. Structural providers may omit it. */
export interface WriterOwnership { accounting: RuntimeAccounting; retain(lease: RuntimeLease): void }

export interface PandocAstPort {
  readonly executionLimits?: Readonly<{maxHeapBytes?: number; maxRssBytes?: number; timeoutMs?: number}>
  readonly budget?: Readonly<PandocAstBudget>
  exportAst(ast: PandocDocument, format: PandocAstFormat, options: PandocAstOptions, ownership?: WriterOwnership): Promise<PandocAstResult>
  convertMathMl(input: MathMlConversionInput, signal?: AbortSignal, ownership?: WriterOwnership): Promise<MathMlConversionResult>
  dispose(): Promise<void>
}
export type * from './types.js'
export { validatePandocAst } from './validate.js'
export { createPandocAstPort } from './client.js'
export { PandocError } from './error.js'
