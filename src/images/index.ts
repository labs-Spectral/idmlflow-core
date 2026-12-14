import { createImageConversionPort } from './port.js'
import type { ImageConversionConfig, ImageConversionPort } from './types.js'

export { imageConversionDefaults } from './limits.js'
export { imageMagickAsset } from './asset.js'
export { ImageConversionRefusal } from './types.js'
export type { ImageConversionPort, ImageConversionConfig, ImageConversionLimits, ImageConversionInput, ImageConversionOutput } from './types.js'

/** The module Worker and the caller-supplied asset are acquired on first eligible conversion. */
export function createBrowserImageConversionPort(config: ImageConversionConfig): ImageConversionPort {
  return createImageConversionPort(config, () => new Worker(new URL('./images.worker.js', import.meta.url), { type: 'module' }))
}
