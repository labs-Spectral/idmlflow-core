import { expect, test } from 'vitest'
import { isContract, operationNames } from '../src/generated/contracts.js'
import { validArguments, validResult } from '../src/generated/validation.js'
import { HandleOwnership } from '../src/worker/handles.js'

const preparation = { session: 1, slot: 4 }
const recipe = 'tiff-to-png-v1'
const sourceSha256 = '1'.repeat(64)
const outputSha256 = '2'.repeat(64)
const converter = 'imagemagick-wasm'
const converterVersion = '0.0.46'
const assetSha256 = '9d4d47d8cce4317c8dd2c05a57d896d71d99af454ac5d2ab51b43058cee417ae'
const provenance = { index: 0, recipe, sourceSha256, converter, converterVersion, assetSha256, outputSha256 }
const supplement = { ...provenance, preparation, generation: 4, modelHash: 'model', profileHash: 'profile', pngBase64: 'AA==' }
const versions = { schemaVersion: 1, protocolVersion: 1, profileVersion: 1, engineVersion: '0.3.0' }

test('derivative supply has a typed worker operation and a byte-free result', () => {
  expect(operationNames).toContain('supplyImageDerivative')
  expect(isContract('ProjectionTarget', {})).toBe(true)
  expect(isContract('ProjectionTarget', { imageConversion: recipe })).toBe(true)
  expect(isContract('ProjectionTarget', { imageConversion: 'tiff-to-jpeg' })).toBe(false)
  expect(validArguments('supplyImageDerivative', [preparation, supplement])).toBe(true)
  const { preparation: _preparation, ...incomplete } = supplement
  expect(validArguments('supplyImageDerivative', [preparation, incomplete])).toBe(false)
  expect(validArguments('supplyImageDerivative', [preparation, { ...supplement, index: Number.MAX_SAFE_INTEGER + 1 }])).toBe(false)
  expect(validResult('supplyImageDerivative', { versions, diagnostics: [], value: {
    ...provenance, sourceMediaType: 'image/tiff', sourceByteLength: 140,
    outputMediaType: 'image/png', outputByteLength: 70, width: 3, height: 2,
  } })).toBe(true)
})

test('both preparation handle references in a derivative supply belong to the current worker', () => {
  const ownership = new HandleOwnership()
  ownership.adopt('preparePandoc', { value: { id: preparation } })
  expect(() => ownership.check('supplyImageDerivative', [preparation, supplement])).not.toThrow()
  expect(() => ownership.check('supplyImageDerivative', [preparation, { ...supplement, preparation: { ...preparation } }]))
    .toThrow(expect.objectContaining({ code: 'invalid_handle' }))
})
