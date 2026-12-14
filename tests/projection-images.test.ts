import { createHash } from 'node:crypto'
import { expect, test, vi } from 'vitest'
import type { IdmlClient } from '../src/client.js'
import type { Output } from '../src/generated/contracts.js'
import { imageMagickAsset } from '../src/images/asset.js'
import { ImageConversionRefusal, type ImageConversionInput } from '../src/images/types.js'
import { convertPreparedImage, RetainedDerivatives, supplyPreparedImages } from '../src/projection-images.js'
import type { ResourceRequest } from '../src/resource-host.js'
import { png } from './fixtures/assembly.js'

const digest = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex')
const source = Uint8Array.of(1, 2, 3)
const image: Output.ImageConversionRequest = {
  index: 0,
  source: { part: 'Spreads/Spread.xml', nativeId: 'placed-photo', locator: { unit: 'unicodeScalar', line: 5, column: 8 } },
  origin: { kind: 'manifest', id: 'photo' },
  sourceMediaType: 'image/vnd.adobe.photoshop',
  sourceSha256: digest(source),
  sourceByteLength: source.length,
  width: 1,
  height: 1,
  orientation: 1,
  recipe: 'psd-to-png-v1',
  psdComposite: { layerSectionOffset: 0, compositeOffset: 4, layerCount: 0, alpha: false },
}
const binding = { id: { session: 3, slot: 1 } as Output.PreparationId, generation: 1, modelHash: 'model', profileHash: 'profile' }

test('reuses only a verified PSD derivative and binds its receipt to each live preparation', async () => {
  let supplied = new Uint8Array()
  const port = {
    async dispose() {},
    convert: vi.fn(async (input: ImageConversionInput) => {
      supplied = new Uint8Array(png)
      return {
        bytes: supplied, sourceSha256: input.sourceSha256, outputSha256: digest(png), outputByteLength: png.length,
        recipe: input.recipe, width: 1, height: 1, converter: 'imagemagick-wasm' as const,
        converterVersion: '0.0.46' as const, assetSha256: imageMagickAsset.wasm.sha256,
      }
    }),
  }
  const cache = new RetainedDerivatives(png.length, 1)
  const signal = new AbortController().signal
  const convert = (preparation: typeof binding, request: Output.ImageConversionRequest, bytes: Uint8Array<ArrayBuffer>) =>
    convertPreparedImage(preparation, request, bytes, port, png.length, signal, undefined, undefined, undefined, cache)
  const first = await convert(binding, image, source)
  expect(port.convert).toHaveBeenCalledWith(expect.objectContaining({
    recipe: 'psd-to-png-v1', width: 1, height: 1, psdComposite: image.psdComposite,
  }), signal, undefined)
  supplied[0] ^= 1
  const next = { ...binding, id: { session: 3, slot: 2 } as Output.PreparationId, generation: 2 }
  const second = await convert(next, { ...image, index: 2, origin: { kind: 'manifest', id: 'repeat' } }, source)
  expect(second.bytes).toBe(first.bytes)
  expect(second.bytes).toEqual(png)
  expect(second.supplement).toMatchObject({ preparation: next.id, generation: next.generation, index: 2 })
  expect(port.convert).toHaveBeenCalledOnce()

  const distinct = Uint8Array.of(1, 2, 4)
  await expect(convert(next, image, distinct)).rejects.toMatchObject({ diagnostic: { code: 'asset_integrity' } })
  const third = await convert(next, { ...image, sourceSha256: digest(distinct) }, distinct)
  expect(port.convert).toHaveBeenCalledTimes(2)
  expect(third.bytes).toBe(first.bytes)
  expect(third.supplement.sourceSha256).not.toBe(first.supplement.sourceSha256)
})

test('reports bound PSD codec refusals while keeping cancellation and infrastructure failures fatal', async () => {
  const refuseImageDerivative = vi.fn()
  const supplyImageDerivative = vi.fn()
  const client = { refuseImageDerivative, supplyImageDerivative } as unknown as IdmlClient
  const preparation = { ...binding, imageRequests: [image] } as Output.ProjectionPreparation
  const release = vi.fn()
  const host = {
    async read(request: ResourceRequest) {
      return { ...request, status: 'ok' as const, ownership: 'transfer' as const, bytes: source, byteLength: source.length, release }
    },
  }
  const budget = { maxInputBytes: 1024, maxFiles: 4, maxNodes: 4, maxDepth: 4, maxOutputBytes: 1024 }
  const convert = vi.fn()
  const port = { convert, async dispose() {} }
  const controller = new AbortController()
  const run = () => supplyPreparedImages(client, preparation, host, port, budget, controller.signal)

  convert.mockRejectedValueOnce(new ImageConversionRefusal('budget', 'PSD exceeds the codec limits'))
  expect((await run()).size).toBe(0)
  expect(refuseImageDerivative).toHaveBeenCalledWith(binding.id, {
    preparation: binding.id, generation: binding.generation, modelHash: binding.modelHash, profileHash: binding.profileHash,
    index: image.index, sourceSha256: image.sourceSha256, reason: 'budget',
  }, { signal: controller.signal })

  convert.mockRejectedValueOnce(Error('ImageMagick asset could not be loaded'))
  await expect(run()).rejects.toThrow('ImageMagick asset could not be loaded')
  convert.mockImplementationOnce(() => {
    controller.abort(new DOMException('cancel PSD conversion', 'AbortError'))
    throw new ImageConversionRefusal('timeout', 'unexpected refusal')
  })
  await expect(run()).rejects.toThrow('cancel PSD conversion')
  expect(refuseImageDerivative).toHaveBeenCalledOnce()
  expect(supplyImageDerivative).not.toHaveBeenCalled()
  expect(release).toHaveBeenCalledTimes(3)
})
