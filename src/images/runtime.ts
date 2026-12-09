import {
  Density, ImageMagick, Magick, MagickFormat, MagickImageInfo, MagickReadSettings, Orientation, ResourceLimits, initializeImageMagick,
} from '@imagemagick/magick-wasm'
import { imageMagickAsset, verifyImageWasm } from './asset.js'
import { boundWasmMemory } from './memory.js'
import { copyDisplayPng } from './png.js'
import type { ImageWorkerEndpoint, ImageWorkerRequest } from './protocol.js'
import { inspectTiff } from './tiff.js'

async function initialize(bytes: Uint8Array<ArrayBuffer>, maxHeapBytes: number) {
  await verifyImageWasm(bytes)
  const program = await WebAssembly.compile(boundWasmMemory(bytes, maxHeapBytes))
  await initializeImageMagick(program)
  if (!Magick.imageMagickVersion.startsWith(imageMagickAsset.runtimeVersion + ' '))
    throw new Error('ImageMagick runtime version differs from the pinned asset')
}

function convert({ bytes, limits }: ImageWorkerRequest) {
  const source = inspectTiff(bytes, limits)
  const { width, height, orientation, icc } = source
  const iccColor = icc && String.fromCharCode(...icc.subarray(16, 20))
  if (iccColor !== undefined && !((iccColor === 'RGB ' && source.color === 2) ||
      (iccColor === 'GRAY' && (source.color === 0 || source.color === 1))))
    throw new Error('TIFF ICC profile color space is incompatible with its samples')
  ResourceLimits.width = BigInt(limits.maxPixels)
  ResourceLimits.height = BigInt(limits.maxPixels)
  // The pinned pixel cache requires its area to be strictly below this threshold.
  ResourceLimits.area = BigInt(limits.maxPixels) + 1n
  ResourceLimits.memory = BigInt(limits.maxHeapBytes)
  ResourceLimits.maxMemoryRequest = BigInt(limits.maxHeapBytes)
  ResourceLimits.maxProfileSize = BigInt(limits.maxProfileBytes)
  ResourceLimits.disk = 0n
  // LibTIFF needs one extra slot while opening even a single-image TIFF.
  ResourceLimits.listLength = 2n
  const settings = new MagickReadSettings({ format: MagickFormat.Tiff, frameIndex: 0, frameCount: 1 })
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
    const profile = image.getProfile('icc')?.data
    if (profile?.length !== icc?.length || (icc && icc.some((value, i) => profile?.[i] !== value)))
      throw new Error('ImageMagick TIFF ICC profile differs from the validated source')
    for (const name of image.profileNames) if (name !== 'icc') image.removeProfile(name)
    image.settings.setDefine(MagickFormat.Png, 'exclude-chunk', 'date,time,text,exif')
    if (iccColor) {
      // Keep recognized sRGB profiles in iCCP and prevent neutral RGB from becoming grayscale.
      image.settings.setDefine(MagickFormat.Png, 'preserve-iCCP', 'true')
      const colorType = iccColor === 'GRAY' ? (image.hasAlpha ? '4' : '0') : (image.hasAlpha ? '6' : '2')
      image.settings.setDefine(MagickFormat.Png, 'color-type', colorType)
    }
    const png = image.write(MagickFormat.Png, data => copyDisplayPng(data, image.width, image.height, iccColor, limits.maxOutputBytes))
    return { bytes: png, width: image.width, height: image.height }
  })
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
      const result = convert(request)
      endpoint.post({ id: request.id, ok: true, ...result }, [result.bytes.buffer])
    } catch (error) {
      endpoint.post({ id: request.id, ok: false, message: error instanceof Error ? error.message : 'Image conversion failed' })
    }
  })
}
