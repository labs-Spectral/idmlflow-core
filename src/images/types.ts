import type { ImageColorTransform, ImageConversionRecipe, ImageDerivativeRefusalReason, Output } from '../generated/contracts.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'

export interface ImageConversionLimits {
  maxInputBytes: number
  maxOutputBytes: number
  maxPixels: number
  maxProfileBytes: number
  /** Number of source Photoshop layer records. The codec only reads the saved composite. */
  maxPsdLayers?: number
  /** WASM linear memory ceiling in bytes, in whole 64 KiB pages. */
  maxHeapBytes: number
  timeoutMs: number
}

export interface ImageConversionConfig {
  /** Supply the original pinned wasm32 asset. The returned bytes remain yours. */
  loadWasm(signal: AbortSignal): Promise<Uint8Array>
  /** Input, output, pixel, ICC and PSD layer ceilings may be lowered from the recipe defaults. */
  limits?: Partial<ImageConversionLimits>
}

export interface ImageConversionInput {
  bytes: Uint8Array
  sourceSha256: string
  sourceByteLength: number
  recipe: ImageConversionRecipe
  /** Native admission data. Required for the PSD recipe. */
  psdComposite?: Output.PsdComposite
  /** Present for an admitted CMYK source with an embedded ICC profile. */
  colorTransform?: ImageColorTransform
  width?: number
  height?: number
}

export class ImageConversionRefusal extends Error {
  constructor(readonly reason: ImageDerivativeRefusalReason, message: string) {
    super(message)
    this.name = 'ImageConversionRefusal'
  }
}

export interface ImageConversionOutput {
  bytes: Uint8Array<ArrayBuffer>
  sourceSha256: string
  outputSha256: string
  outputByteLength: number
  width: number
  height: number
  recipe: ImageConversionRecipe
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
