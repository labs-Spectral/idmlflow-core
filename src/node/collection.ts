import type { Readable } from 'node:stream'
import { isAbsolute } from 'node:path'
import { isContract, type Output } from '../generated/contracts.js'
import { effectiveBudget } from '../pandoc/budget.js'
import { createNodeImageConversionPort } from './images-port.js'
import { imageMagickAsset } from '../images/asset.js'
import { ImageConversionRefusal } from '../images/types.js'
import { canRefuseImage, convertPreparedImage } from '../projection-images.js'
import { qualifyMath, writeProjection } from '../projection.js'
import type { ResourceHost } from '../resource-host.js'
import { createSupervisedPort, readPinnedWasm, type NodePandocBudget } from './pandoc-ast-port.js'
import { positive } from './pandoc-protocol.js'

type ObjectMap = Record<string, unknown>
function record(value: unknown): value is ObjectMap {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}
function fields(value: object, keys: string[]) {
  return Object.keys(value).length === keys.length && keys.every((key) => Object.hasOwn(value, key))
}
function protocol(): never {
  throw new Error('Invalid native helper protocol')
}
function bytes(value: unknown, max: number) {
  if (typeof value !== 'string' || value.length > 4 * Math.ceil(max / 3)) throw new Error('Helper file byte limit')
  const decoded = Buffer.from(value, 'base64')
  if (decoded.length > max || decoded.toString('base64') !== value) protocol()
  return Uint8Array.from(decoded)
}
export async function readRequest(stream: Readable, limit: number) {
  if (!positive(limit)) protocol()
  let size = 0
  const chunks: Buffer[] = []
  for await (const chunk of stream) {
    size += chunk.length
    if (size > limit) throw new Error('Native helper protocol byte limit')
    chunks.push(chunk)
  }
  const request: unknown = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(chunks, size)))
  if (
    !record(request) ||
    !fields(request, ['version', 'kind', 'data', 'config']) ||
    request.version !== 1 ||
    (request.kind !== 'math' && request.kind !== 'write' && request.kind !== 'image') ||
    !record(request.data) ||
    !record(request.config)
  )
    protocol()
  return { kind: request.kind, config: request.config, data: request.data } as const
}

export async function handleRequest(
  request: Awaited<ReturnType<typeof readRequest>>,
  signal: AbortSignal,
  witnessFd: number,
) {
  const { data, config } = request
  const { timeoutMs, pandocWasmPath } = config
  if (
    !fields(config, ['budget', 'timeoutMs', 'pandocWasmPath']) ||
    !record(config.budget) ||
    !fields(config.budget, ['maxInputBytes', 'maxOutputBytes', 'maxNodes', 'maxDepth', 'maxFiles', 'maxRssBytes']) ||
    typeof config.budget.maxRssBytes !== 'number' ||
    typeof timeoutMs !== 'number' ||
    !positive(timeoutMs) ||
    typeof pandocWasmPath !== 'string' ||
    !isAbsolute(pandocWasmPath)
  )
    protocol()
  const budget = effectiveBudget(config.budget as NodePandocBudget)
  const port = createSupervisedPort(
    { budget: { ...budget, maxRssBytes: config.budget.maxRssBytes }, timeoutMs, pandocWasmPath },
    witnessFd,
  )
  try {
    if (request.kind === 'math') {
      if (!fields(data, ['id', 'generation', 'modelHash', 'profileHash', 'mathRequests'])) protocol()
      const { id, generation, modelHash, profileHash, mathRequests } = data
      if (
        !isContract('PreparationId', id) ||
        typeof generation !== 'number' ||
        !positive(generation) ||
        typeof modelHash !== 'string' ||
        typeof profileHash !== 'string' ||
        !Array.isArray(mathRequests) ||
        mathRequests.length > budget.maxNodes ||
        !mathRequests.every((r) => isContract('MathRequest', r))
      )
        protocol()
      return {
        supplements: await qualifyMath({ id, generation, modelHash, profileHash, mathRequests }, port, budget, signal),
      }
    }
    if (request.kind === 'image') {
      if (!fields(data, ['id', 'generation', 'modelHash', 'profileHash', 'request', 'imageWasmPath',
        ...(Object.hasOwn(data, 'maxOutputBytes') ? ['maxOutputBytes'] : [])])) protocol()
      const { id, generation, modelHash, profileHash, request: image, imageWasmPath,
        maxOutputBytes = budget.maxInputBytes } = data
      if (!isContract('PreparationId', id) || typeof generation !== 'number' || !positive(generation) ||
          typeof modelHash !== 'string' || typeof profileHash !== 'string' ||
          !isContract('ImageConversionRequest', image) || !fields(image.origin, ['kind', 'id']) ||
          image.sourceByteLength > budget.maxInputBytes ||
          !positive(image.sourceByteLength) || typeof maxOutputBytes !== 'number' ||
          !Number.isSafeInteger(maxOutputBytes) || maxOutputBytes < 0 || maxOutputBytes > budget.maxInputBytes ||
          typeof imageWasmPath !== 'string' || !isAbsolute(imageWasmPath) ||
          Object.keys(image).some(k => !['index', 'source', 'origin', 'sourceMediaType', 'sourceSha256', 'sourceByteLength',
            'width', 'height', 'orientation', 'iccSha256', 'iccByteLength', 'colorTransform', 'recipe', 'psdComposite', 'sourceData'].includes(k))) protocol()
      const source = bytes(image.sourceData, image.sourceByteLength)
      const codec = createNodeImageConversionPort({
        loadWasm: active => readPinnedWasm(imageWasmPath, imageMagickAsset.wasm, 'magick.wasm', () => active.throwIfAborted(), 'image.load'),
      })
      try {
        const { supplement } = await convertPreparedImage({ id, generation, modelHash, profileHash }, image, source,
          codec, maxOutputBytes, signal)
        return { supplement }
      } catch (error) {
        signal.throwIfAborted()
        if (!(error instanceof ImageConversionRefusal) || !canRefuseImage(image, error.reason)) throw error
        return { refusal: { preparation: id, generation, modelHash, profileHash,
          index: image.index, sourceSha256: image.sourceSha256, reason: error.reason } }
      } finally { await codec.dispose() }
    }
    if (request.kind !== 'write') protocol()
    const { projection, versions, generation, diagnostics, resources, reference } = data
    if (
      !fields(data, ['projection', 'versions', 'generation', 'diagnostics', 'resources', 'reference',
        ...(Object.hasOwn(data, 'derivatives') ? ['derivatives'] : [])]) ||
      !isContract('PandocProjection', projection) ||
      !isContract('Versions', versions) ||
      typeof generation !== 'number' ||
      !positive(generation) ||
      !Array.isArray(diagnostics) ||
      !diagnostics.every((d) => isContract('Diagnostic', d)) ||
      !record(resources)
    )
      protocol()
    const derivatives = new Map<number, Uint8Array<ArrayBuffer>>()
    const encoded = data.derivatives
    if (encoded !== undefined && !record(encoded)) protocol()
    const expected = new Set<number>()
    for (const { derivation, origin } of projection.resources) {
      if (!derivation) continue
      if (!origin || !fields(origin, ['kind', 'id']) || !fields(derivation, [
        'index', 'recipe', 'sourceMediaType', 'sourceSha256', 'sourceByteLength', 'outputMediaType', 'outputSha256',
        'outputByteLength', 'width', 'height', 'converter', 'converterVersion', 'assetSha256',
        ...(Object.hasOwn(derivation, 'colorTransform') ? ['colorTransform'] : []),
      ])) protocol()
      expected.add(derivation.index)
    }
    if (expected.size !== Object.keys(encoded ?? {}).length || expected.size > budget.maxFiles) protocol()
    if (expected.size) {
      const originals = new Set(projection.resources.flatMap(r =>
        !r.derivation && !r.placeholder && r.origin?.kind === 'manifest' ? [r.origin.id] : []))
      if (originals.size !== Object.keys(resources).length || [...originals].some(id => !Object.hasOwn(resources, id)))
        protocol()
    }
    let remaining = budget.maxInputBytes
    for (const index of expected) {
      if (!encoded || !Object.hasOwn(encoded, index)) protocol()
      const png = bytes(encoded[index], remaining)
      remaining -= png.length
      derivatives.set(index, png)
    }
    const host: ResourceHost = {
      async read(need, active) {
        active.throwIfAborted()
        if (!Object.hasOwn(resources, need.resourceId)) protocol()
        const owned = bytes(resources[need.resourceId], Math.min(need.maxBytes, budget.maxInputBytes))
        return { ...need, status: 'ok', ownership: 'transfer', bytes: owned, byteLength: owned.length, release() {} }
      },
    }
    let referenceDoc
    if (reference !== null) {
      if (!record(reference) || !fields(reference, ['filename', 'bytes']) || typeof reference.filename !== 'string')
        protocol()
      referenceDoc = { filename: reference.filename, bytes: bytes(reference.bytes, budget.maxInputBytes) }
    }
    const artifact = await writeProjection(
      projection.receipt.target,
      port,
      host,
      { budget, signal, referenceDoc },
      async () => ({ projection, derivatives, versions, generation, diagnostics: diagnostics as Output.Diagnostic[] }),
    )
    const files = Object.fromEntries(
      Object.entries(artifact.files).map(([name, b]) => [name, Buffer.from(b).toString('base64')]),
    )
    return {
      document: Buffer.from(artifact.bytes).toString('base64'),
      files,
      receipt: artifact.receipt,
      diagnostics: artifact.diagnostics,
    }
  } finally {
    await port.dispose()
  }
}
