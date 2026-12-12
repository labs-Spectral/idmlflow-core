import { measureJson, snapshotJson } from '../pandoc/budget.js'
import { failure } from '../pandoc/error.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { sha256 } from '../projection-files.js'
import type { CompositionLimits } from './types.js'

export const invalid = (message: string) => failure('invalid_contract', 'pandoc.validate', message)
export const limit = (message: string) => failure('limit_exceeded', 'pandoc.resources', message)
export const integrity = (message: string) => failure('asset_integrity', 'pandoc.resources', message)

export function compositionLimits(
  input: Partial<CompositionLimits> | undefined,
  budget: PandocAstBudget
): CompositionLimits {
  const limits = {
    maxSelectionBytes: input?.maxSelectionBytes ?? budget.maxInputBytes,
    maxOccurrences: input?.maxOccurrences ?? Math.min(1024, budget.maxNodes),
    maxSourceBytes: input?.maxSourceBytes ?? budget.maxInputBytes,
    maxResourceReadBytes: input?.maxResourceReadBytes ?? budget.maxInputBytes,
  }
  for (const n of Object.values(limits))
    if (!Number.isSafeInteger(n) || n < 1) throw invalid('Expected positive composition limits')
  return limits
}

/** Incremental graph admission across all operands of one operation. */
export function graphBudget(budget: PandocAstBudget, owner?: RuntimeLease) {
  let bytesLeft = budget.maxInputBytes,
    nodesLeft = budget.maxNodes
  return {
    capture<T>(value: T): T {
      return snapshotJson(value, { ...budget, maxInputBytes: bytesLeft, maxNodes: nodesLeft }, (bytes, nodes) => {
        bytesLeft -= bytes
        nodesLeft -= nodes
        owner?.grow('composition captured input', 8 * bytes + 128 * nodes)
      }).snapshot as T
    },
  }
}

/** Input is already owned JSON. Sorting object fields keeps equivalent profiles and scopes stable. */
export async function fingerprint(value: unknown, budget: PandocAstBudget, accounting?: RuntimeAccounting) {
  const scratch = accounting?.reserve({})
  try {
    measureJson(value, budget, (bytes, nodes) =>
      scratch?.grow('canonical binding JSON, sorted keys and UTF-8', 12 * bytes + 256 * nodes)
    )
    const wire = JSON.stringify(value, (_key, v: unknown) => {
      if (v && typeof v === 'object' && !Array.isArray(v)) {
        const record = v as Record<string, unknown>
        return Object.fromEntries(
          Object.keys(record)
            .sort()
            .map((key) => [key, record[key]])
        )
      }
      return v
    })
    return await sha256(new TextEncoder().encode(wire), accounting)
  } finally {
    scratch?.release()
  }
}
