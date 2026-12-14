import type { AssemblyDocument, AssemblyFile, AssemblyLimits } from '../assembly.js'
import type { ImageConversionPolicy, Limits, MappingProfile, Output, ReferencePolicy } from '../generated/contracts.js'
import type { ImageConversionLimits } from '../images/types.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import type { ProjectedArtifact, ProjectedMedia, ProjectionOptions, WriterEvidence } from '../projection.js'

export type CompositionFormat = 'markdown' | 'docx' | 'odt'
export type CompositionSelector =
  { readonly resourceId: string } | { readonly relativePath: string; readonly archivePath?: string }
export type CompositionSource =
  AssemblyDocument | { readonly files: readonly AssemblyFile[]; readonly document?: CompositionSelector }
export interface CompositionOccurrence {
  readonly id: string
  readonly source: CompositionSource
  readonly mapping: MappingProfile
  /** A chapter scope asserts that this host's manifest is independently authoritative for this chapter. */
  readonly scope?: 'chapter' | 'shared'
  readonly provenance?: Readonly<Record<string, string>>
}
export interface CompositionRequest {
  readonly occurrences: readonly CompositionOccurrence[]
  readonly order: { readonly source: string; readonly modifiedByUser: boolean }
  readonly referencePolicy: ReferencePolicy
  readonly metadata?: { readonly title?: string; readonly lang?: string }
  readonly target: {
    readonly format: CompositionFormat
    readonly imageConversion?: ImageConversionPolicy
  } & Readonly<Pick<ProjectionOptions, 'wordStyleNames' | 'markdownMediaDirectory' | 'referenceDoc'>>
}
export interface CompositionLimits {
  maxOccurrences: number
  /** Sum of Blob sizes in all supplied file selections, including repeated selections. */
  maxSelectionBytes: number
  /** Cumulative length of the selected IDML inputs, including repeats. */
  maxSourceBytes: number
  /** Cumulative supplied resource bytes, including qualification and writer rereads. */
  maxResourceReadBytes: number
}
export interface ComposeOptions extends Pick<
  ProjectionOptions,
  'budget' | 'accounting' | 'signal' | 'imageConversion' | 'retainArtifact'
> {
  expectedBinding?: string
  occurrenceBudget?: PandocAstBudget
  compositionLimits?: Partial<CompositionLimits>
  /** Overrides the client's assembly defaults and bounds the native limits of each opened source. */
  assemblyLimits?: AssemblyLimits
}
export interface CompositionIssue {
  kind: 'info' | 'warning' | 'correction' | 'blocker'
  occurrenceId: string | null
  diagnostic: Output.Diagnostic
}
export interface CompositionCost {
  occurrencesPrepared: number
  sourceBytes: number
  resourceReadBytes: number
  elapsedMs: number
}
export interface CompositionCounts {
  info: number
  warnings: number
  corrections: number
  blockers: number
  byCode: Record<string, number>
}
export interface CompositionPreparation {
  compositionLimits: CompositionLimits
  occurrenceBudget: PandocAstBudget
  idmlHeapBytes: number | null
  sharedBytes: number | null
  writerLimits: NonNullable<import('../pandoc/port.js').PandocAstPort['executionLimits']> | null
  imageLimits: Readonly<ImageConversionLimits> | null
  imageRecipe: ImageConversionPolicy | null
}
export type CompositionEligibility = {
  issues: CompositionIssue[]
  cost: CompositionCost
  counts: CompositionCounts
} & ({ exportable: true; binding: string } | { exportable: false; binding: null })
export interface CompositionFingerprint {
  sha256: string
  byteLength: number
}
export interface ObservedResource {
  resourceId: string
  relativePath: string
  status: 'ok' | 'missing' | 'ambiguous' | 'limit' | 'cancelled'
  sha256: string | null
  byteLength: number | null
}
export interface CompositionChapterReceipt {
  id: string
  position: number
  source: CompositionFingerprint & {
    selection: 'collected-files' | 'supplied-document'
    relativePath: string
    sourcePath: string
    resourceId: string
    archivePath: string | null
  }
  scope: 'chapter' | 'shared'
  nativeLimits: Limits
  scopeSha256: string
  mappingSha256: string
  nativeProfileHash: string
  callerProvenance: Readonly<Record<string, string>> | null
  reads: ObservedResource[]
  media: (Omit<ProjectedMedia, 'locations'> & { assetKey: string | null })[]
  notes: Pick<Output.ProjectionParagraphOrigin, 'note' | 'source' | 'placement'>[]
  listAnalysis: Omit<Output.ListAnalysis, 'mapped'>
  diagnostics: Output.Diagnostic[]
}
export interface CompositionReceipt {
  kind: 'composition'
  version: 1
  binding: string
  format: CompositionFormat
  order: CompositionRequest['order']
  referencePolicy: ReferencePolicy
  metadata: NonNullable<CompositionRequest['metadata']>
  occurrences: CompositionChapterReceipt[]
  issues: CompositionIssue[]
  counts: CompositionCounts
  preparation: CompositionPreparation
  runtime: { pandoc: '3.9'; engine: Output.Versions }
  options: WriterEvidence['options']
  artifact: CompositionFingerprint
  assets: Record<string, CompositionFingerprint & { mediaType: string; locations: string[] }>
  files: Record<string, CompositionFingerprint>
  writerStderr: string
}
export type ComposedArtifact = Omit<ProjectedArtifact, 'receipt' | 'format'> & {
  receipt: CompositionReceipt
  format: CompositionFormat
}
