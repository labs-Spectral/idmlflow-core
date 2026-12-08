import calibration from './runtime-calibration.json' with { type: 'json' }
import manifest from './wasm/asset-manifest.json' with { type: 'json' }
import { failure } from './pandoc/error.js'

export { createRuntimeBudget } from './runtime-accounting.js'

/** Versioned reference settings shipped in both the full pack and text snapshot. */
export const runtimeProfiles = Object.freeze({
  schemaVersion: 1,
  browser: Object.freeze({ ...calibration.browser }),
  cli: Object.freeze({
    ...calibration.cli,
    engine: Object.freeze({ ...calibration.cli.engine }),
    pandoc: Object.freeze({ ...calibration.cli.pandoc }),
  }),
})

export type BrowserHostPolicy = {
  idmlHeapBytes: number
  pandocHeapBytes: number
  maxSharedBytes: number
}

export interface BrowserRuntimeProfile extends BrowserHostPolicy {
  schemaVersion: number
  evidence: string
  measuredIdmlHeapBytes: number
  measuredPandocHeapBytes: number
}
function positive(value: number) {
  return Number.isSafeInteger(value) && value > 0
}
export function validateRuntimeProfile(profile: BrowserRuntimeProfile) {
  if (
    profile?.schemaVersion !== 1 ||
    profile.evidence !== calibration.browser.evidence ||
    calibration.asset !== manifest.files['idmlflow_bg.wasm'].sha256 ||
    Object.entries(calibration.browser).some(
      ([key, value]) => profile[key as keyof BrowserRuntimeProfile] !== value,
    ) ||
    !positive(profile.idmlHeapBytes) ||
    !positive(profile.pandocHeapBytes) ||
    !positive(profile.maxSharedBytes)
  ) {
    throw failure('invalid_contract', 'pandoc.validate', 'Expected a measured, versioned browser profile')
  }
}
