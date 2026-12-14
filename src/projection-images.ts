import type { IdmlClient } from './client.js'
import type { ImageConversionRecipe, ImageDerivativeRefusalReason, ImageDerivativeSupplement, Output } from './generated/contracts.js'
import { ImageConversionRefusal, type ImageConversionOutput, type ImageConversionPort } from './images/types.js'
import { imageMagickAsset } from './images/asset.js'
import { classified, failure } from './pandoc/error.js'
import type { PandocAstBudget } from './pandoc/types.js'
import { readManifest, sha256 } from './projection-files.js'
import type { ResourceHost } from './resource-host.js'
import type { RuntimeAccounting, RuntimeLease } from './runtime-accounting.js'
import { fixedByteView } from './wasm/bytes.js'

export type DerivativeFiles = ReadonlyMap<number, Uint8Array<ArrayBuffer>>
export function canRefuseImage(request: Output.ImageConversionRequest, reason?: ImageDerivativeRefusalReason) {
  return request.recipe === 'psd-to-png-v1' || request.colorTransform === 'cmyk-to-srgb-v1' ||
    reason === 'budget' || (reason === 'profile' && typeof request.iccSha256 === 'string')
}
function imageBudget(recoverable: boolean, message: string) {
  return recoverable
    ? new ImageConversionRefusal('budget', message)
    : failure('limit_exceeded', 'pandoc.resources', message)
}

// The composed gather owns these indexes across all scoped native preparations.
export class RetainedDerivatives {
  private readonly pngs = new Map<string, Uint8Array<ArrayBuffer>>()
  private readonly conversions = new Map<string, ImageConversionOutput>()
  constructor(private remainingBytes: number, private remainingFiles: number) {}

  find(recipe: ImageConversionRecipe, sourceSha256: string) {
    return this.conversions.get(recipe + ':' + sourceSha256)
  }

  remember(output: ImageConversionOutput, owner?: RuntimeLease) {
    owner?.grow('verified image conversion index entry', 512)
    this.conversions.set(output.recipe + ':' + output.sourceSha256, output)
  }

  async capture(view: Uint8Array, digest: string, owner?: RuntimeLease, accounting?: RuntimeAccounting,
    recoverable: boolean = false) {
    if (typeof digest !== 'string' || digest.length !== 64 || !/^[a-f0-9]{64}$/.test(digest))
      throw failure('asset_integrity', 'pandoc.resources', 'Invalid PNG digest')
    const existing = this.pngs.get(digest)
    if (existing) {
      if (existing.length !== view.length || existing.some((byte, i) => byte !== view[i]))
        throw failure('asset_integrity', 'pandoc.resources', 'Conflicting bytes for verified PNG identity')
      return existing
    }
    if (view.length > this.remainingBytes || this.remainingFiles < 1)
      throw imageBudget(recoverable, 'Verified PNGs exceed the combined writer file budget')
    this.remainingBytes -= view.length
    this.remainingFiles--
    const bytes = await verifiedPng(view, digest, owner, accounting)
    this.pngs.set(digest, bytes)
    return bytes
  }
}

async function verifiedPng(view: Uint8Array, digest: string, owner?: RuntimeLease, accounting?: RuntimeAccounting) {
  owner?.grow('retained writer PNG and index', view.length + 128)
  const bytes = new Uint8Array(view)
  if (await sha256(bytes, accounting) !== digest)
    throw failure('asset_integrity', 'pandoc.resources', 'Image converter output digest differs from its PNG')
  return bytes
}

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
    throw failure('invalid_contract', 'pandoc.resources', 'Invalid prepared image data')
  owner?.grow('decoded image and binary string', 3 * length)
  const raw = atob(data)
  if (raw.length !== length) throw failure('asset_integrity', 'pandoc.resources', 'Prepared image length mismatch')
  const bytes = new Uint8Array(length)
  for (let i = 0; i < length; i++) bytes[i] = raw.charCodeAt(i)
  return bytes
}

export async function convertPreparedImage(preparation: Binding, request: Output.ImageConversionRequest,
  source: Uint8Array<ArrayBuffer>, port: ImageConversionPort, maxOutput: number, signal: AbortSignal,
  working?: RuntimeLease, retained?: RuntimeLease, accounting?: RuntimeAccounting, shared?: RetainedDerivatives) {
  signal.throwIfAborted()
  if (source.length !== request.sourceByteLength || await sha256(source, accounting) !== request.sourceSha256) {
    const format = request.recipe === 'tiff-to-png-v1' ? 'TIFF' : 'PSD'
    throw failure('asset_integrity', 'pandoc.resources', format + ' source differs from native preparation', request.source.part)
  }
  signal.throwIfAborted()
  let returned: RuntimeLease | undefined
  try {
    const { sourceByteLength, sourceSha256, recipe, psdComposite, colorTransform } = request
    const psd = recipe === 'psd-to-png-v1'
    if (psd && !psdComposite)
      throw failure('invalid_contract', 'pandoc.resources', 'Prepared PSD has no composite descriptor', request.source.part)
    // The manifest read and source hash have been verified for this occurrence even on a cache hit.
    const cached = shared?.find(recipe, sourceSha256)
    const output = cached ?? await port.convert({
      bytes: source, sourceByteLength, sourceSha256, recipe,
      ...(colorTransform && { colorTransform }),
      ...(psdComposite && { psdComposite, width: request.width, height: request.height }),
    }, signal, accounting && { accounting, retain: lease => { returned = lease } })
    signal.throwIfAborted()
    const view = fixedByteView(output.bytes)
    const { outputByteLength, outputSha256, converter, converterVersion, assetSha256, width, height } = output
    if (!view?.length || view.length !== outputByteLength)
      throw failure('limit_exceeded', 'pandoc.resources', 'Invalid derivative size or writer input budget exceeded')
    if (output.sourceSha256 !== sourceSha256 || output.recipe !== recipe || converter !== imageMagickAsset.converter ||
        converterVersion !== imageMagickAsset.converterVersion || assetSha256 !== imageMagickAsset.wasm.sha256 ||
        width !== (request.orientation >= 5 ? request.height : request.width) ||
        height !== (request.orientation >= 5 ? request.width : request.height))
      throw failure('asset_integrity', 'pandoc.resources', 'Image converter provenance differs from the prepared request')
    if (view.length > maxOutput)
      throw imageBudget(canRefuseImage(request), 'Invalid derivative size or writer input budget exceeded')
    if (!returned && !cached) working?.grow('injected image output', outputByteLength)
    const bytes = cached?.bytes ?? (shared ? await shared.capture(view, outputSha256, retained, accounting, canRefuseImage(request))
      : await verifiedPng(view, outputSha256, retained, accounting))
    signal.throwIfAborted()
    if (!cached) shared?.remember({
      bytes, recipe, sourceSha256, converter, converterVersion, assetSha256, outputSha256, outputByteLength, width, height,
    }, retained)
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
    if (error instanceof ImageConversionRefusal && canRefuseImage(request, error.reason)) throw error
    throw classified(error, 'conversion_failed', 'pandoc.resources', request.source.part)
  } finally { returned?.release() }
}

export async function supplyPreparedImages(client: IdmlClient, preparation: Output.ProjectionPreparation,
  host: ResourceHost, port: ImageConversionPort | undefined, budget: PandocAstBudget, signal: AbortSignal,
  owner?: RuntimeLease, accounting?: RuntimeAccounting, shared?: RetainedDerivatives): Promise<DerivativeFiles> {
  const files = new Map<number, Uint8Array<ArrayBuffer>>()
  const requests = preparation.imageRequests ?? []
  if (!requests.length) return files
  if (!port) throw failure('unsupported_rule', 'pandoc.resources', 'Prepared image requires an image conversion port', requests[0].source.part)
  if (requests.length > budget.maxFiles) throw failure('limit_exceeded', 'pandoc.resources', 'Too many prepared images')
  const sessionId = crypto.randomUUID()
  let remaining = budget.maxInputBytes
  for (const request of requests) {
    const working = accounting?.reserve({})
    try {
      signal.throwIfAborted()
      if (request.sourceByteLength > budget.maxInputBytes)
        throw imageBudget(canRefuseImage(request), 'Prepared image exceeds input budget')
      const source = request.origin.kind === 'manifest'
        ? await readManifest(host, { resourceId: request.origin.id, purpose: 'image', maxBytes: request.sourceByteLength,
          generation: preparation.generation, sessionId, jobId: request.index + 1 }, signal, working)
        : decodeSource(request.sourceData, request.sourceByteLength, working)
      const { bytes, supplement } = await convertPreparedImage(preparation, request, source, port, remaining,
        signal, working, owner, accounting, shared)
      await client.supplyImageDerivative(preparation.id, supplement, { signal })
      remaining -= bytes.length
      if (shared) owner?.grow('scoped derivative index entry', 96)
      files.set(request.index, bytes)
    } catch (error) {
      signal.throwIfAborted()
      if (!(error instanceof ImageConversionRefusal) || !canRefuseImage(request, error.reason)) throw error
      await client.refuseImageDerivative(preparation.id, {
        preparation: preparation.id, generation: preparation.generation, modelHash: preparation.modelHash,
        profileHash: preparation.profileHash, index: request.index, sourceSha256: request.sourceSha256, reason: error.reason,
      }, { signal })
    } finally { working?.release() }
  }
  return files
}
