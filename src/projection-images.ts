import type { IdmlClient } from './client.js'
import type { ImageDerivativeSupplement, Output } from './generated/contracts.js'
import type { ImageConversionPort } from './images/types.js'
import { imageMagickAsset } from './images/asset.js'
import { classified, failure } from './pandoc/error.js'
import type { PandocAstBudget } from './pandoc/types.js'
import { readManifest, sha256 } from './projection-files.js'
import type { ResourceHost } from './resource-host.js'
import type { RuntimeAccounting, RuntimeLease } from './runtime-accounting.js'
import { fixedByteView } from './wasm/bytes.js'

export type DerivativeFiles = ReadonlyMap<number, Uint8Array<ArrayBuffer>>
type Binding = Pick<Output.ProjectionPreparation, 'id' | 'generation' | 'modelHash' | 'profileHash'>

function encodeBase64(bytes: Uint8Array) {
  // Whole 3-byte groups keep the concatenated chunks canonical and bound the argument stack.
  const chunks: string[] = []
  for (let offset = 0; offset < bytes.length; offset += 12_288)
    chunks.push(btoa(String.fromCharCode(...bytes.subarray(offset, offset + 12_288))))
  return chunks.join('')
}
function decodeSource(data: string | undefined | null, length: number, owner?: RuntimeLease) {
  if (typeof data !== 'string' || data.length !== 4 * Math.ceil(length / 3))
    throw failure('invalid_contract', 'pandoc.resources', 'Invalid prepared TIFF data')
  owner?.grow('decoded TIFF and binary string', 3 * length)
  const raw = atob(data)
  if (raw.length !== length) throw failure('asset_integrity', 'pandoc.resources', 'Prepared TIFF length mismatch')
  const bytes = new Uint8Array(length)
  for (let i = 0; i < length; i++) bytes[i] = raw.charCodeAt(i)
  return bytes
}

export async function convertPreparedImage(preparation: Binding, request: Output.ImageConversionRequest,
  source: Uint8Array<ArrayBuffer>, port: ImageConversionPort, maxOutput: number, signal: AbortSignal,
  working?: RuntimeLease, retained?: RuntimeLease, accounting?: RuntimeAccounting) {
  signal.throwIfAborted()
  if (source.length !== request.sourceByteLength || await sha256(source, accounting) !== request.sourceSha256)
    throw failure('asset_integrity', 'pandoc.resources', 'TIFF source differs from native preparation', request.source.part)
  signal.throwIfAborted()
  let returned: RuntimeLease | undefined
  try {
    const { sourceByteLength, sourceSha256, recipe } = request
    const output = await port.convert({ bytes: source, sourceByteLength, sourceSha256, recipe }, signal,
      accounting && { accounting, retain: lease => { returned = lease } })
    signal.throwIfAborted()
    const view = fixedByteView(output.bytes)
    const { outputByteLength, outputSha256, converter, converterVersion, assetSha256 } = output
    if (!view?.length || view.length !== outputByteLength || view.length > maxOutput)
      throw failure('limit_exceeded', 'pandoc.resources', 'Invalid derivative size or writer input budget exceeded')
    if (output.sourceSha256 !== sourceSha256 || output.recipe !== recipe || converter !== imageMagickAsset.converter ||
        converterVersion !== imageMagickAsset.converterVersion || assetSha256 !== imageMagickAsset.wasm.sha256 ||
        output.width !== (request.orientation >= 5 ? request.height : request.width) ||
        output.height !== (request.orientation >= 5 ? request.width : request.height))
      throw failure('asset_integrity', 'pandoc.resources', 'Image converter provenance differs from the prepared request')
    if (!returned) working?.grow('injected image output', outputByteLength)
    retained?.grow('retained writer PNG and index', outputByteLength + 128)
    const bytes = new Uint8Array(view)
    if (await sha256(bytes, accounting) !== outputSha256)
      throw failure('asset_integrity', 'pandoc.resources', 'Image converter output digest differs from its PNG')
    signal.throwIfAborted()
    const encoded = 4 * Math.ceil(bytes.length / 3)
    const chunkArguments = 8 * Math.min(12_288, bytes.length)
    working?.grow('PNG base64 chunks, binary strings and native request wire', 12 * encoded + 2 * bytes.length + chunkArguments + 8192)
    const supplement: ImageDerivativeSupplement = {
      preparation: preparation.id, generation: preparation.generation, modelHash: preparation.modelHash,
      profileHash: preparation.profileHash, index: request.index, recipe, sourceSha256, converter, converterVersion,
      assetSha256, outputSha256, pngBase64: encodeBase64(bytes),
    }
    return { bytes, supplement }
  } catch (error) {
    signal.throwIfAborted()
    throw classified(error, 'conversion_failed', 'pandoc.resources', request.source.part)
  } finally { returned?.release() }
}

export async function supplyPreparedImages(client: IdmlClient, preparation: Output.ProjectionPreparation,
  host: ResourceHost, port: ImageConversionPort | undefined, budget: PandocAstBudget, signal: AbortSignal,
  owner?: RuntimeLease, accounting?: RuntimeAccounting): Promise<DerivativeFiles> {
  const files = new Map<number, Uint8Array<ArrayBuffer>>()
  const requests = preparation.imageRequests ?? []
  if (!requests.length) return files
  if (!port) throw failure('unsupported_rule', 'pandoc.resources', 'Prepared TIFF requires an image conversion port', requests[0].source.part)
  if (requests.length > budget.maxFiles) throw failure('limit_exceeded', 'pandoc.resources', 'Too many prepared images')
  const sessionId = crypto.randomUUID()
  let remaining = budget.maxInputBytes
  for (const request of requests) {
    const working = accounting?.reserve({})
    try {
      signal.throwIfAborted()
      if (request.sourceByteLength > budget.maxInputBytes)
        throw failure('limit_exceeded', 'pandoc.resources', 'Prepared TIFF exceeds input budget')
      const source = request.origin.kind === 'manifest'
        ? await readManifest(host, { resourceId: request.origin.id, purpose: 'image', maxBytes: request.sourceByteLength,
          generation: preparation.generation, sessionId, jobId: request.index + 1 }, signal, working)
        : decodeSource(request.sourceData, request.sourceByteLength, working)
      const { bytes, supplement } = await convertPreparedImage(preparation, request, source, port, remaining,
        signal, working, owner, accounting)
      await client.supplyImageDerivative(preparation.id, supplement, { signal })
      remaining -= bytes.length
      files.set(request.index, bytes)
    } finally { working?.release() }
  }
  return files
}
