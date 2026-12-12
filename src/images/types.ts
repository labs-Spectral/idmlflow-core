import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'

export interface ImageConversionLimits {
  maxInputBytes: number
  maxOutputBytes: number
  maxPixels: number
  maxProfileBytes: number
  /** WASM linear memory ceiling in bytes, in whole 64 KiB pages. */
  maxHeapBytes: number
  timeoutMs: number
}

export interface ImageConversionConfig {
  /** Supply the original pinned wasm32 asset. The returned bytes remain yours. */
  loadWasm(signal: AbortSignal): Promise<Uint8Array>
  /** Input, output, pixel and ICC ceilings may be lowered from the recipe defaults. */
  limits?: Partial<ImageConversionLimits>
}

export interface ImageConversionInput {
  bytes: Uint8Array
  sourceSha256: string
  sourceByteLength: number
  recipe: 'tiff-to-png-v1'
}

export interface ImageConversionOutput {
  bytes: Uint8Array<ArrayBuffer>
  sourceSha256: string
  outputSha256: string
  outputByteLength: number
  width: number
  height: number
  recipe: 'tiff-to-png-v1'
  converter: 'imagemagick-wasm'
  converterVersion: '0.0.46'
  assetSha256: string
}

export interface ImageOwnership {
  accounting: RuntimeAccounting
  retain(lease: RuntimeLease): void
}

export interface ImageConversionPort {
  readonly limits?: Readonly<ImageConversionLimits>
  convert(input: ImageConversionInput, signal: AbortSignal, context?: ImageOwnership): Promise<ImageConversionOutput>
  /** Cancels active work and resolves when its worker and loader ownership have retired. */
  dispose(): Promise<void>
}
