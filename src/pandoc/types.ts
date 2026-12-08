import type { ProjectionFormat } from '../generated/contracts.js'

export type PandocDocument = {
  'pandoc-api-version': readonly [1, 23, 1, 1]
  meta: Readonly<Record<string, unknown>>
  blocks: readonly unknown[]
}
export type PandocAstFormat = Exclude<ProjectionFormat, 'ast'>
export type PandocAstBudget = {
  maxInputBytes: number
  maxOutputBytes: number
  maxDepth: number
  maxNodes: number
  maxFiles: number
}
export type PandocAstOptions = {
  files?: Readonly<Record<string, Uint8Array>>
  referenceDoc?: { filename: string; bytes: Uint8Array }
  budget: PandocAstBudget
  signal?: AbortSignal
}
export type PandocAstResult = { bytes: Uint8Array; mimeType: string; stderr: string; runtimeVersion: '3.9' }
export type MathMlConversionInput = { sourceId: string; mathmlSha256: string; mode: 'inline' | 'display'; mathml: string }
export type MathMlConversionResult =
  | { status: 'converted'; tex: string; converter: 'pandoc'; runtimeVersion: '3.9' }
  | { status: 'unsupported'; diagnostic: string }
export type BrowserPandocAstConfig = { maxHeapBytes?: number; budget: PandocAstBudget; loadPandocWasm(signal?: AbortSignal): Promise<Uint8Array> }

export const writerMimeTypes = {
  markdown: 'text/markdown', docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  odt: 'application/vnd.oasis.opendocument.text', epub: 'application/epub+zip',
}

export function writerResultBytes(result: PandocAstResult | MathMlConversionResult) {
  if ('bytes' in result) return result.bytes.byteLength + 2 * result.stderr.length
  return 2 * (result.status === 'converted' ? result.tex : result.diagnostic).length
}
