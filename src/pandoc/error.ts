import type { Output } from '../generated/contracts.js'

type Code = 'invalid_contract' | 'resource_missing' | 'limit_exceeded' | 'unsupported_rule' | 'conversion_failed'
  | 'composition-unsafe-link' | 'composition-unsafe-field' | 'composition-unsupported-part' | 'composition-note-numbering'
  | 'composition-reference-style' | 'composition-raw-content' | 'composition-binding-mismatch'
  | 'incompatible_version' | 'cancelled' | 'asset_integrity' | 'worker_failed' | 'port_disposed'
export type PandocPhase = 'pandoc.validate' | 'pandoc.resources' | 'pandoc.load' | 'pandoc.export' | 'pandoc.math' | 'pandoc.worker'

/** Public rejected operations carry the engine's diagnostic shape in diagnostic.
 * Cancellation keeps the standard DOMException named AbortError. */
export class PandocError extends Error {
  constructor(readonly diagnostic: Output.Diagnostic) {
    super(diagnostic.message)
    this.name = 'PandocError'
  }
}

export function failure(code: Code, phase: PandocPhase | 'image.load', message: string, part: string | null = null) {
  return new PandocError({ code, phase, message, part, locator: null, severity: 'error' })
}

export function cancelled(part: string | null = null) {
  const { diagnostic } = failure('cancelled', 'pandoc.worker', 'Pandoc operation cancelled', part)
  return Object.assign(new DOMException(diagnostic.message, 'AbortError'), { diagnostic })
}

export function classified(error: unknown, code: Code, phase: PandocPhase, part: string | null = null): PandocError {
  if (error instanceof PandocError) {
    if (part !== null && error.diagnostic.part === null) return new PandocError({ ...error.diagnostic, part })
    return error
  }
  return failure(code, phase, error instanceof Error ? error.message : String(error), part)
}
