import {
  ClassType, ColorProfile, ColorSpace, ColorTransformMode, Density, ImageMagick, Magick, MagickError, MagickErrorSeverity,
  MagickFormat, MagickImageInfo, MagickReadSettings, Orientation, PixelChannel, Quantum, RenderingIntent, ResourceLimits,
  initializeImageMagick, type IMagickImage,
} from '@imagemagick/magick-wasm'
import { imageMagickAsset, verifyImageWasm } from './asset.js'
import { boundWasmMemory } from './memory.js'
import { PngOutputLimitError, copyDisplayPng, type IccColor } from './png.js'
import { srgbProfileBase64 } from './srgb.js'
import type { ImageWorkerEndpoint, ImageWorkerRequest } from './protocol.js'
import { inspectPsd, psdGrayBlockPixels, savedPsdComposite } from './psd.js'
import { inspectTiff } from './tiff.js'
import { ImageConversionRefusal } from './types.js'

async function initialize(bytes: Uint8Array<ArrayBuffer>, maxHeapBytes: number) {
  await verifyImageWasm(bytes)
  const program = await WebAssembly.compile(boundWasmMemory(bytes, maxHeapBytes))
  await initializeImageMagick(program)
  if (!Magick.imageMagickVersion.startsWith(imageMagickAsset.runtimeVersion + ' '))
    throw new Error('ImageMagick runtime version differs from the pinned asset')
}

function setResourceLimits(limits: ImageWorkerRequest['limits']) {
  ResourceLimits.width = BigInt(limits.maxPixels)
  ResourceLimits.height = BigInt(limits.maxPixels)
  // The pinned pixel cache requires its area to be strictly below this threshold.
  ResourceLimits.area = BigInt(limits.maxPixels) + 1n
  ResourceLimits.memory = BigInt(limits.maxHeapBytes)
  ResourceLimits.maxMemoryRequest = BigInt(limits.maxHeapBytes)
  ResourceLimits.maxProfileSize = BigInt(limits.maxProfileBytes)
  ResourceLimits.disk = 0n
  // Both pinned decoders use one extra list slot for a single image.
  ResourceLimits.listLength = 2n
}

function sameProfile(image: IMagickImage, profile: Uint8Array | undefined) {
  const decoded = image.getProfile('icc')?.data
  return decoded?.length === profile?.length && !profile?.some((value, i) => decoded?.[i] !== value)
}

function resourceError(error: unknown) {
  return error instanceof PngOutputLimitError ||
    (error instanceof MagickError && (error.severity === MagickErrorSeverity.ResourceLimitError ||
      error.severity === MagickErrorSeverity.CacheError))
}

function transformToSrgb(image: IMagickImage, limits: ImageWorkerRequest['limits']) {
  const target = Uint8Array.from(atob(srgbProfileBase64), char => char.charCodeAt(0))
  if (target.length > limits.maxProfileBytes)
    throw new ImageConversionRefusal('budget', 'The sRGB destination exceeds the image profile limit')
  const inputSpace = image.colorSpace
  if (inputSpace !== ColorSpace.CMYK)
    throw new ImageConversionRefusal('decode', 'The decoded image is not CMYK')
  const hasAlpha = image.hasAlpha
  image.renderingIntent = RenderingIntent.Relative
  image.blackPointCompensation = true
  try {
    image.transformColorSpace(new ColorProfile(target), ColorTransformMode.HighRes)
  } catch (error) {
    if (resourceError(error)) throw error
    if (error instanceof MagickError)
      throw new ImageConversionRefusal('profile', 'The CMYK ICC profile could not be transformed to sRGB')
    throw error
  }
  if (image.colorSpace !== ColorSpace.sRGB || image.hasAlpha !== hasAlpha || !sameProfile(image, target))
    throw new ImageConversionRefusal('profile', 'The CMYK ICC profile did not produce the expected sRGB image')
}

function unmattePhotoshopGray(image: IMagickImage) {
  // Photoshop stores its merged grayscale samples matted against white.
  // The pinned PSD decoder already removes that matte for RGB.
  image.classType = ClassType.Direct
  const { width, height, channelCount } = image
  const max = Quantum.max
  const rowsPerBlock = Math.max(1, Math.floor(psdGrayBlockPixels / width))
  image.getPixels(pixels => {
    const gray = pixels.getChannelIndex(PixelChannel.Gray)
    const alpha = pixels.getChannelIndex(PixelChannel.Alpha)
    if (gray < 0 || alpha < 0 || gray === alpha)
      throw new ImageConversionRefusal('decode', 'The PSD composite did not decode as grayscale with alpha')
    for (let y = 0; y < height; y += rowsPerBlock) {
      const rows = Math.min(rowsPerBlock, height - y)
      const block = pixels.getReadOnlyArea(0, y, width, rows).slice()
      for (let i = 0; i < block.length; i += channelCount) {
        const opacity = block[i + alpha]
        if (opacity > 0 && opacity < max)
          block[i + gray] = Math.max(0, Math.round(max * (block[i + gray] - max + opacity) / opacity))
      }
      pixels.setArea(0, y, width, rows, block)
    }
  })
}

function displayPng(image: IMagickImage, iccColor: IccColor | undefined,
  limits: ImageWorkerRequest['limits'], colorType?: string, depth?: string) {
  for (const name of image.profileNames) if (name !== 'icc') image.removeProfile(name)
  image.settings.setDefine(MagickFormat.Png, 'exclude-chunk', 'date,time,text,exif')
  if (iccColor) image.settings.setDefine(MagickFormat.Png, 'preserve-iCCP', 'true')
  if (colorType) image.settings.setDefine(MagickFormat.Png, 'color-type', colorType)
  if (depth) image.settings.setDefine(MagickFormat.Png, 'bit-depth', depth)
  const { width, height } = image
  const png = image.write(MagickFormat.Png, data => copyDisplayPng(data, width, height, iccColor, limits.maxOutputBytes))
  return { bytes: png, width, height }
}

function convertTiff({ bytes, limits }: ImageWorkerRequest) {
  const source = inspectTiff(bytes, limits)
  const { width, height, orientation, icc, cmyk } = source
  setResourceLimits(limits)
  const settings = new MagickReadSettings({ format: MagickFormat.Tiff, frameIndex: 0, frameCount: 1 })
  try {
    const info = MagickImageInfo.create(bytes, settings)
    if (info.format !== MagickFormat.Tiff || info.width !== width || info.height !== height ||
        (info.orientation || Orientation.TopLeft) !== orientation)
      throw new Error('ImageMagick TIFF header differs from the validated source')
    return ImageMagick.read(bytes, settings, image => {
      const density = image.density
      image.autoOrient()
      image.orientation = Orientation.Undefined
      if (orientation >= 5 && density.x && density.y) image.density = new Density(density.y, density.x, density.units)
      if (image.width !== (orientation >= 5 ? height : width) || image.height !== (orientation >= 5 ? width : height))
        throw new Error('ImageMagick TIFF orientation produced unexpected dimensions')
      if (!sameProfile(image, icc)) {
        if (icc) throw new ImageConversionRefusal('profile', 'The TIFF ICC profile did not survive decoding')
        throw new Error('ImageMagick unexpectedly added an ICC profile while decoding TIFF')
      }
      if (cmyk) {
        if (image.hasAlpha !== source.alpha)
          throw new ImageConversionRefusal('decode', 'The CMYK TIFF decoded with unexpected alpha')
        transformToSrgb(image, limits)
      }
      const iccColor = icc && (source.color === 0 || source.color === 1 ? 'GRAY' : 'RGB ')
      // Prevent an RGB PNG with only neutral pixels from becoming grayscale when it has an ICC profile.
      const colorType = iccColor === 'GRAY' ? (image.hasAlpha ? '4' : '0') :
        iccColor === 'RGB ' ? (image.hasAlpha ? '6' : '2') : undefined
      return displayPng(image, iccColor, limits, colorType, cmyk ? '8' : undefined)
    })
  } catch (error) {
    if (error instanceof PngOutputLimitError)
      throw new ImageConversionRefusal('budget', error.message)
    if (resourceError(error))
      throw new ImageConversionRefusal('budget', 'The TIFF exceeds an image conversion limit')
    if (cmyk && error instanceof MagickError)
      throw new ImageConversionRefusal('decode', 'ImageMagick could not decode the CMYK TIFF')
    throw error
  }
}

async function convertPsd({ bytes, limits }: ImageWorkerRequest, psd: NonNullable<ImageWorkerRequest['psd']>) {
  const { width, height, composite } = psd
  const source = inspectPsd(bytes, composite, width, height, limits)
  const input = await savedPsdComposite(source)
  setResourceLimits(limits)
  const settings = new MagickReadSettings({ format: MagickFormat.Psd, frameIndex: 0, frameCount: 1 })
  try {
    return ImageMagick.read(input, settings, image => {
      if (image.width !== width || image.height !== height || image.hasAlpha !== source.alpha)
        throw new ImageConversionRefusal('decode', 'Decoded PSD composite differs from the prepared dimensions or alpha')
      if (!sameProfile(image, source.icc))
        throw new ImageConversionRefusal('profile', 'The PSD ICC profile did not survive decoding')
      if (source.mode === 'cmyk') transformToSrgb(image, limits)
      if (source.whiteMatte) unmattePhotoshopGray(image)
      const gray = source.mode === 'grayscale' || source.mode === 'bitmap'
      const iccColor = source.icc && (gray ? 'GRAY' : 'RGB ')
      image.orientation = Orientation.Undefined
      const colorType = gray ? (source.alpha ? '4' : '0') : (source.alpha ? '6' : '2')
      return displayPng(image, iccColor, limits, colorType, '8')
    })
  } catch (error) {
    if (resourceError(error))
      throw new ImageConversionRefusal('budget', 'PSD composite exceeds the image encoder resource limit')
    if (error instanceof MagickError)
      throw new ImageConversionRefusal('decode', 'ImageMagick could not decode the saved PSD composite')
    throw error
  }
}

export function installImageWorker(endpoint: ImageWorkerEndpoint) {
  let initialized: Promise<void> | undefined
  endpoint.receive(async request => {
    try {
      if (request.wasm) {
        if (initialized) throw new Error('ImageMagick Worker already initialized')
        initialized = initialize(request.wasm, request.limits.maxHeapBytes)
        // Do not keep the verified source asset reachable from the warm Worker.
        request.wasm = undefined
      }
      if (!initialized) throw new Error('Missing ImageMagick WASM asset')
      await initialized
      const result = request.psd ? await convertPsd(request, request.psd) : convertTiff(request)
      endpoint.post({ id: request.id, ok: true, ...result }, [result.bytes.buffer])
    } catch (error) {
      endpoint.post({
        id: request.id, ok: false, message: error instanceof Error ? error.message : 'Image conversion failed',
        ...(error instanceof ImageConversionRefusal && { refusal: error.reason }),
      })
    }
  })
}
