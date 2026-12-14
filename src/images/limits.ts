import { memoryCapPages } from './memory.js'
import type { ImageConversionLimits } from './types.js'

const MiB = 1024 * 1024
/** Input, output, pixel, ICC and PSD layer defaults are the recipe ceilings and may be lowered. */
export const imageConversionDefaults: Readonly<Required<ImageConversionLimits>> = Object.freeze({
  maxInputBytes: 64 * MiB,
  maxOutputBytes: 64 * MiB,
  maxPixels: 25_000_000,
  maxProfileBytes: 4 * MiB,
  maxPsdLayers: 64,
  maxHeapBytes: 256 * MiB,
  timeoutMs: 30_000,
})

export function imageLimits(limits: Partial<ImageConversionLimits> | undefined): Required<ImageConversionLimits> {
  const values = { ...imageConversionDefaults }
  const ceilings = { ...imageConversionDefaults, timeoutMs: 2 ** 31 - 1, maxHeapBytes: 2 ** 32 }
  for (const key of Object.keys(ceilings) as (keyof ImageConversionLimits)[]) {
    const requested = limits?.[key]
    const value = requested === undefined ? values[key] : requested
    if (!Number.isSafeInteger(value) || value <= 0 || value > ceilings[key])
      throw new Error('Invalid image conversion limit ' + key)
    values[key] = value
  }
  memoryCapPages(values.maxHeapBytes)
  return values
}
