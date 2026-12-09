import { nameLengthMessage, wordStyleLimit } from './word-compatibility.js'
import { chargeSnapshot, snapshotJson } from '../pandoc/budget.js'
import { failure } from '../pandoc/error.js'
import type { PandocAstBudget } from '../pandoc/types.js'
import type { RuntimeLease } from '../runtime-accounting.js'

export interface WordStyleName {
  readonly family: 'paragraph' | 'character'
  readonly roles: readonly string[]
  readonly name: string
  readonly referenceStyleId?: string
}

export type StyleFamily = WordStyleName['family']
export interface ResolvedWordStyle {
  family: StyleFamily
  roles: readonly string[]
  name: string
  styleId: string
}
export interface WordStyleReceipt {
  policy: 'word-primary-names-v1'
  styles: ResolvedWordStyle[]
}
export const roleKey = (family: StyleFamily, roles: readonly string[]) => JSON.stringify([family, ...roles])
export function displayKey(name: string) {
  return name.normalize('NFKC').replace(/[\s\p{White_Space}]+/gu, ' ').trim().toUpperCase().normalize('NFKC')
}

const validText = (s: unknown): s is string => typeof s === 'string' && /[^\s\p{White_Space}]/u.test(s) &&
  !/[^\u0009\u000A\u000D\u0020-\uD7FF\uE000-\uFFFD\u{10000}-\u{10FFFF}]/u.test(s)
export const validWordPrimary = (s: unknown): s is string => validText(s) && !s.includes(',')
const validRole = (s: unknown) => typeof s === 'string' && /^\p{Alphabetic}[\p{Alphabetic}\p{Number}_-]*$/u.test(s)
const fields = new Set(['family', 'roles', 'name', 'referenceStyleId'])

export function captureWordStyleNames(input: unknown, format: string | undefined, budget: PandocAstBudget, owner?: RuntimeLease) {
  if (input === undefined) return
  if (format !== 'docx') throw failure('unsupported_rule', 'pandoc.validate', 'Word style names require DOCX output')
  const invalid = () => failure('invalid_contract', 'pandoc.validate', 'Invalid Word style name entry or ordered role tuple')
  if (!Array.isArray(input)) throw invalid()
  const { snapshot } = snapshotJson(input, budget, chargeSnapshot(owner))
  const entries = new Map<string, WordStyleName>()
  for (const row of snapshot as WordStyleName[]) {
    if (!row || typeof row !== 'object' || Object.keys(row).some(k => !fields.has(k)) ||
      !['paragraph', 'character'].includes(row.family) || !Array.isArray(row.roles) || !row.roles.length ||
      !row.roles.every(validRole) || !validWordPrimary(row.name) || (row.referenceStyleId !== undefined && !validText(row.referenceStyleId))) throw invalid()
    if (row.name.length > wordStyleLimit) throw failure('invalid_contract', 'pandoc.validate', nameLengthMessage)
    owner?.grow('Word option index', 256 + row.roles.reduce((sum, role) => sum + 16 + 8 * role.length, 0))
    if (new Set(row.roles).size !== row.roles.length) throw invalid()
    const key = roleKey(row.family, row.roles)
    if (entries.has(key)) throw failure('invalid_contract', 'pandoc.validate', 'Duplicate Word style name tuple: ' + key)
    entries.set(key, row)
  }
  return entries
}

export const defaultPrimary = new Map([
  ['IDML-P-first-paragraph', 'First Paragraph'],
  ['IDML-P-epigraph', 'Epigraph'],
  ['IDML-P-figure-caption', 'Figure Caption'],
  ['IDML-P-ordered-list-abc', 'Ordered List ABC'],
  ['IDML-C-largecaps', 'Large Capitals'],
])
