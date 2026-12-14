import type { Output, PsdCompositeMode } from '../generated/contracts.js'
import { validIccProfile } from './icc.js'
import { ImageConversionRefusal, type ImageConversionLimits } from './types.js'

const opaqueLayerSection = Uint8Array.of(0, 0, 0, 0)
// The PSD decoder recognizes the document-level merged-alpha marker. This
// section contains two zero-length tags and no original layer records.
const transparentLayerSection = Uint8Array.of(
  0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0,
  56, 66, 73, 77, 77, 116, 114, 110, 0, 0, 0, 0, // 8BIM Mtrn
  56, 66, 73, 77, 80, 97, 116, 116, 0, 0, 0, 0, // 8BIM Patt
)
const resourceSignature = 0x3842494d // 8BIM
export const psdGrayBlockPixels = 32_768
const inflateChunkBytes = 4096
// A 4 KiB deflate input chunk can expand to about 4 MiB even when the
// source declares a very small image. Allow two chunks in flight.
const inflateBurstBytes = 8 * 1024 * 1024

function decodeError(message: string) { return new ImageConversionRefusal('decode', message) }
function limitError(message: string) { return new ImageConversionRefusal('budget', message) }

const psdModes = {
  bitmap: { id: 0, depth: 1, channels: 1, space: 'GRAY' },
  grayscale: { id: 1, depth: 8, channels: 1, space: 'GRAY' },
  rgb: { id: 3, depth: 8, channels: 3, space: 'RGB ' },
  cmyk: { id: 4, depth: 8, channels: 4, space: 'CMYK' },
} as const

interface PsdSource {
  readonly mode: PsdCompositeMode
  readonly bytes: Uint8Array<ArrayBuffer>
  readonly resources: Uint8Array[]
  readonly icc?: Uint8Array
  readonly alpha: boolean
  readonly whiteMatte: boolean
  readonly width: number
  readonly height: number
  readonly compression: number
  readonly payload: Uint8Array<ArrayBuffer>
  readonly savedSamples: number
  readonly decoderChannels: number
  readonly decoderParts: Uint8Array[]
  readonly decoderBytes: number
}

export function inspectPsd(bytes: Uint8Array<ArrayBuffer>, composite: Output.PsdComposite,
  width: number, height: number, limits: Required<ImageConversionLimits>): PsdSource {
  const { layerSectionOffset, compositeOffset, layerCount, alpha, mode = 'rgb' } = composite
  const colorMode = mode ?? 'rgb'
  if (!Object.hasOwn(psdModes, colorMode)) throw new Error('Invalid saved PSD composite color mode')
  const { id, depth, channels: baseChannels, space } = psdModes[colorMode]
  if (!Number.isSafeInteger(layerCount) || layerCount < 0 || typeof alpha !== 'boolean' ||
      !Number.isSafeInteger(layerSectionOffset) || layerSectionOffset < 34 || layerSectionOffset + 4 > bytes.length ||
      !Number.isSafeInteger(compositeOffset) || compositeOffset < layerSectionOffset + 4 || compositeOffset + 2 > bytes.length)
    throw new Error('Invalid saved PSD composite descriptor')
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (view.getUint32(0) !== 0x38425053 || view.getUint16(4) !== 1 ||
      bytes.subarray(6, 12).some(value => value !== 0) ||
      view.getUint16(22) !== depth || view.getUint16(24) !== id ||
      view.getUint32(26) !== 0 || 34 + view.getUint32(30) !== layerSectionOffset ||
      layerSectionOffset + 4 + view.getUint32(layerSectionOffset) !== compositeOffset)
    throw new Error('PSD source header differs from the prepared composite')
  const channels = view.getUint16(12)
  if (channels < baseChannels + Number(alpha) || channels > 56 ||
      (colorMode === 'bitmap' && channels !== 1) ||
      ((colorMode === 'bitmap' || colorMode === 'cmyk') && alpha) ||
      width !== view.getUint32(18) || height !== view.getUint32(14) ||
      width < 1 || height < 1 || width > 30_000 || height > 30_000)
    throw new Error('PSD source dimensions or channels differ from the prepared composite')
  if (width * height > limits.maxPixels) throw limitError('PSD source exceeds the image pixel limit')
  if (layerCount > limits.maxPsdLayers) throw limitError('PSD source exceeds the layer count limit')
  const layerDataAt = layerSectionOffset + 4
  if (layerDataAt < compositeOffset) {
    if (compositeOffset - layerDataAt < 4) throw decodeError('Truncated PSD layer information')
    const primaryBytes = view.getUint32(layerDataAt)
    if (primaryBytes) {
      if (primaryBytes < 2 || primaryBytes > compositeOffset - layerDataAt - 4)
        throw decodeError('Malformed PSD layer information')
      const count = view.getInt16(layerDataAt + 4)
      if (Math.abs(count) > limits.maxPsdLayers) throw limitError('PSD source exceeds the layer count limit')
      if ((count && Math.abs(count) !== layerCount) || (count < 0 && !alpha))
        throw new Error('PSD layer metadata differs from the prepared composite')
    }
  }

  // Keep only the admitted display profile and density metadata. No thumbnails
  // or other resource payloads are sent to the decoder.
  const resources: Uint8Array[] = []
  let icc: Uint8Array | undefined
  let density = false
  let resourceCount = 0
  for (let at = 34; at < layerSectionOffset;) {
    if (++resourceCount > 4096) throw limitError('PSD exceeds the image resource record limit')
    if (layerSectionOffset - at < 12 || view.getUint32(at) !== resourceSignature)
      throw decodeError('Malformed PSD image resource')
    const id = view.getUint16(at + 4)
    const pascalBytes = bytes[at + 6] + 1
    const lengthAt = at + 6 + pascalBytes + pascalBytes % 2
    if (lengthAt + 4 > layerSectionOffset) throw decodeError('Malformed PSD image resource length')
    const length = view.getUint32(lengthAt)
    const dataAt = lengthAt + 4
    const next = dataAt + length + length % 2
    if (next > layerSectionOffset) throw decodeError('Truncated PSD image resource')
    if (id === 1057 && (length < 5 || bytes[dataAt + 4] !== 1))
      throw decodeError('PSD has no saved composite image')
    if (id === 1039) {
      if (length > limits.maxProfileBytes) throw limitError('PSD ICC profile exceeds the image profile limit')
      const profile = bytes.subarray(dataAt, dataAt + length)
      if (icc || !validIccProfile(profile, space))
        throw new ImageConversionRefusal('profile', 'Unreadable or incompatible PSD ICC profile')
      icc = profile
      resources.push(bytes.subarray(at, next))
    }
    if (id === 1005 && length === 16 && !density) {
      density = true
      resources.push(bytes.subarray(at, next))
    }
    at = next
  }
  if (colorMode === 'cmyk' && !icc)
    throw new ImageConversionRefusal('profile', 'The CMYK PSD has no embedded ICC profile')
  const compression = view.getUint16(compositeOffset)
  const payload = bytes.subarray(compositeOffset + 2)
  const planeBytes = (depth === 1 ? Math.ceil(width / 8) : width) * height
  const savedSamples = planeBytes * channels
  const decoderChannels = baseChannels + Number(alpha)
  const decoderSamples = planeBytes * decoderChannels
  if (compression > 3 || (depth === 1 && compression === 3) ||
      !payload.length || (compression === 0 && payload.length !== savedSamples))
    throw decodeError('Malformed saved PSD composite image data')
  let decoderParts: Uint8Array[] = []
  let decoderPayloadBytes = decoderSamples
  if (compression === 0) {
    decoderParts = [payload.subarray(0, decoderSamples)]
  } else if (compression === 1) {
    const tableBytes = height * channels * 2
    const wantedTableBytes = height * decoderChannels * 2
    if (tableBytes >= payload.length) throw decodeError('Truncated PSD PackBits row table')
    const table = new DataView(payload.buffer, payload.byteOffset, tableBytes)
    let wantedEnd = tableBytes
    let imageEnd = tableBytes
    for (let row = 0; row < tableBytes; row += 2) {
      const length = table.getUint16(row)
      if (row < wantedTableBytes) wantedEnd += length
      imageEnd += length
    }
    if (imageEnd !== payload.length) throw decodeError('Truncated or oversized PSD PackBits row data')
    decoderParts = [payload.subarray(0, wantedTableBytes), payload.subarray(tableBytes, wantedEnd)]
    decoderPayloadBytes = wantedTableBytes + wantedEnd - tableBytes
  } else if (savedSamples > limits.maxHeapBytes) {
    throw limitError('PSD ZIP composite channel data exceeds the image memory limit')
  }
  const layerBytes = alpha ? transparentLayerSection.length : opaqueLayerSection.length
  const decoderBytes = 34 + resources.reduce((size, data) => size + data.length, 0)
    + layerBytes + 2 + decoderPayloadBytes
  if (decoderBytes + width * height * 4 > limits.maxHeapBytes)
    throw limitError('PSD composite exceeds the image memory limit')
  return {
    bytes, mode: colorMode, resources, icc, alpha, whiteMatte: colorMode === 'grayscale' && alpha && composite.whiteMatte === true,
    width, height, compression, payload, savedSamples,
    decoderChannels, decoderParts, decoderBytes,
  }
}

export function psdScratchBytes(source: PsdSource) {
  const inflation = source.compression >= 2 ? inflateBurstBytes : 0
  // The pinned Q8 Worker copies at most one block of grayscale pixels and alpha.
  const matteBlock = source.whiteMatte ? 2 * psdGrayBlockPixels : 0
  return source.decoderBytes + Math.max(inflation, matteBlock)
}

async function inflateComposite(payload: Uint8Array<ArrayBuffer>, output: Uint8Array<ArrayBuffer>, total: number) {
  let at = 0
  const stream = new ReadableStream<Uint8Array<ArrayBuffer>>({
    pull(controller) {
      const end = Math.min(at + inflateChunkBytes, payload.length)
      if (end > at) controller.enqueue(payload.subarray(at, end))
      at = end
      if (at === payload.length) controller.close()
    },
  }).pipeThrough(new DecompressionStream('deflate'))
  const reader = stream.getReader()
  let written = 0
  try {
    while (true) {
      const { value, done } = await reader.read()
      if (done) break
      if (value.length > total - written)
        throw decodeError('PSD ZIP composite expands beyond its declared pixel data')
      if (written < output.length)
        output.set(value.subarray(0, output.length - written), written)
      written += value.length
    }
  } catch (error) {
    if (error instanceof ImageConversionRefusal) throw error
    throw decodeError('Invalid PSD ZIP composite')
  } finally {
    await reader.cancel().catch(() => {})
  }
  if (written !== total) throw decodeError('Truncated PSD ZIP composite')
}

export async function savedPsdComposite(source: PsdSource) {
  const {
    bytes, resources, alpha, width, compression, payload, decoderBytes,
    decoderChannels, decoderParts, savedSamples,
  } = source
  const layerSection = alpha ? transparentLayerSection : opaqueLayerSection
  const output = new Uint8Array(decoderBytes)
  output.set(bytes.subarray(0, 30))
  const view = new DataView(output.buffer)
  view.setUint16(12, decoderChannels)
  let at = 34
  for (const resource of resources) {
    output.set(resource, at)
    at += resource.length
  }
  view.setUint32(30, at - 34)
  output.set(layerSection, at)
  at += layerSection.length
  const imageData = output.subarray(at + 2)
  if (compression < 2) {
    view.setUint16(at, compression)
    let offset = 0
    for (const part of decoderParts) {
      imageData.set(part, offset)
      offset += part.length
    }
  } else {
    // Normalize Adobe ZIP modes to raw planar samples for the pinned decoder.
    await inflateComposite(payload, imageData, savedSamples)
    if (compression === 3) {
      for (let row = 0; row < imageData.length; row += width) {
        for (let x = 1; x < width; x++) {
          imageData[row + x] += imageData[row + x - 1]
        }
      }
    }
  }
  return output
}
