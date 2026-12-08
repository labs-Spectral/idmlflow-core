import { sha256 } from '../sha256.js'
import { fixedByteView } from '../wasm/bytes.js'
import { classified, failure } from './error.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { effectiveBudget, chargeSnapshot, utf8Length } from './budget.js'
import { checkFilename, checkWriterResources } from './resources.js'
import type { MathMlConversionInput, PandocAstBudget, PandocAstFormat, PandocAstOptions, PandocDocument } from './types.js'
import { snapshotPandocAst } from './validate.js'

export type ExportJob = { kind: 'export'; input: Uint8Array; format: PandocAstFormat; files: Map<string, Uint8Array>
  reference?: string; budget: PandocAstBudget }
export type MathJob = { kind: 'math'; sourceId?: string; input: Uint8Array; mode: 'inline' | 'display'; budget: PandocAstBudget }
export type PandocJob = ExportJob | MathJob
const encode = new TextEncoder()

export function prepareExport(ast: PandocDocument, format: PandocAstFormat, options: PandocAstOptions, host: PandocAstBudget, accounting?: RuntimeAccounting, transferred?: RuntimeLease): ExportJob {
  if (!['markdown', 'docx', 'odt', 'epub'].includes(format)) throw failure('unsupported_rule', 'pandoc.export', 'Unknown Pandoc writer')
  if (!options || Object.keys(options).some(k => !['files', 'referenceDoc', 'budget', 'signal'].includes(k))) {
    throw failure('invalid_contract', 'pandoc.export', 'Unknown Pandoc writer option')
  }
  const budget = effectiveBudget(options.budget, host)
  const scratch = accounting?.reserve({})
  try {
    const { document, bytes } = snapshotPandocAst(ast, budget, chargeSnapshot(scratch))
    transferred?.grow('Pandoc UTF-8 input', bytes)
    let total = bytes
    const serialized = accounting?.reserve({ 'Pandoc serialized AST': 2 * bytes })
    let input: Uint8Array<ArrayBuffer>
    try { input = encode.encode(JSON.stringify(document)) } finally { serialized?.release() }
    const files = new Map<string, Uint8Array>()
    function add(name: string, bytes: Uint8Array) {
      checkFilename(name)
      if (files.has(name)) throw failure('invalid_contract', 'pandoc.resources', 'Pandoc VFS filename collision', name)
      const view = fixedByteView(bytes)
      if (!view) throw failure('invalid_contract', 'pandoc.resources', 'Expected Pandoc file bytes', name)
      const length = view.byteLength
      if (files.size >= budget.maxFiles || length > budget.maxInputBytes - total) throw failure('limit_exceeded', 'pandoc.resources', 'Pandoc file budget exceeded', name)
      total += length
      // Snapshot immediately, even when another host getter resizes this buffer.
      transferred?.grow('Pandoc transferred file and name', length + 128 + 6 * name.length)
      const owned = new Uint8Array(view)
      files.set(name, owned)
    }
    try {
      const supplied = options.files
      if (supplied !== undefined) {
        if (!supplied || Object.prototype.toString.call(supplied) !== '[object Object]') throw failure('invalid_contract', 'pandoc.resources', 'Invalid Pandoc files')
        for (const name in supplied) if (Object.hasOwn(supplied, name)) add(name, supplied[name])
      }
      checkWriterResources(document, format, files, accounting)
      const referenceDoc = options.referenceDoc
      let reference: string | undefined
      if (referenceDoc !== undefined) {
        if (!referenceDoc || typeof referenceDoc !== 'object') throw failure('invalid_contract', 'pandoc.resources', 'Invalid Pandoc reference document')
        if (!['docx', 'odt'].includes(format)) throw failure('unsupported_rule', 'pandoc.resources', 'Reference document requires an Office writer')
        const view = fixedByteView(referenceDoc.bytes)
        reference = referenceDoc.filename
        if (!view) throw failure('invalid_contract', 'pandoc.resources', 'Invalid reference bytes')
        add(reference, view)
      }
      return { kind: 'export', format, input, files, reference, budget }
    } catch (error) { throw classified(error, 'invalid_contract', 'pandoc.resources') }
  } finally { scratch?.release() }
}

export async function prepareMath(input: MathMlConversionInput, budget: PandocAstBudget, transferred?: RuntimeLease, accounting?: RuntimeAccounting): Promise<MathJob & { sourceId: string }> {
  if (!input) throw failure('invalid_contract', 'pandoc.math', 'Missing MathML conversion input')
  const { sourceId, mathmlSha256, mode, mathml } = input
  if (typeof sourceId !== 'string' || !sourceId || !/^[0-9a-f]{64}$/.test(mathmlSha256) ||
    !['inline', 'display'].includes(mode) || typeof mathml !== 'string') throw failure('invalid_contract', 'pandoc.math', 'Invalid MathML conversion input', typeof sourceId === 'string' ? sourceId : null)
  if (mathml.length > budget.maxInputBytes) throw failure('limit_exceeded', 'pandoc.math', 'Pandoc input byte budget exceeded', sourceId)
  const size = utf8Length(mathml)
  if (size > budget.maxInputBytes) throw failure('limit_exceeded', 'pandoc.math', 'Pandoc input byte budget exceeded', sourceId)
  transferred?.grow('Pandoc MathML UTF-8', size)
  const bytes = encode.encode(mathml)
  const digest = accounting?.reserve({ 'MathML digest snapshot': size })
  try { if (await sha256(bytes) !== mathmlSha256) throw failure('asset_integrity', 'pandoc.math', 'MathML bytes differ from their declared source digest', sourceId) } finally { digest?.release() }
  return { kind: 'math', sourceId, input: bytes, mode, budget }
}
