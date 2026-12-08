import { execFileSync } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { compile } from 'json-schema-to-typescript'

const root = fileURLToPath(new URL('../', import.meta.url))
const schema = JSON.parse(execFileSync(process.execPath, [
  'scripts/cargo.mjs', 'run', '--quiet', '--locked', '-p', 'idmlflow-wasm',
  '--example', 'contracts', '--features', 'contract-schema',
], { cwd: root, maxBuffer: 8 * 1024 * 1024, encoding: 'utf8' }))
const dest = new URL('../src/generated/', import.meta.url)
mkdirSync(dest, { recursive: true })
const header = '// Generated from the Rust serde contracts. Run pnpm generate:contracts.\n'
const input = schema.input.definitions
const output = schema.output.definitions
const names = Object.keys({ ...output, ...input }).sort()
const methods = Object.entries(schema.methods)

// JSON Schema formats are annotations. Materialize integer bounds so draft-7 validators
// reject out-of-width bytes, counters and values outside JavaScript's exact integer range.
const integerRange = { uint8: [0, 255], uint32: [0, 4294967295], int64: [Number.MIN_SAFE_INTEGER, Number.MAX_SAFE_INTEGER], uint64: [0, Number.MAX_SAFE_INTEGER] }
function normalize(node) {
  if (node === null || typeof node !== 'object') return
  const types = Array.isArray(node.type) ? node.type : [node.type]
  if (types.includes('integer') && Object.hasOwn(integerRange, node.format)) {
    const [min, max] = integerRange[node.format]
    node.minimum = Math.max(min, node.minimum ?? min)
    node.maximum = Math.min(max, node.maximum ?? max)
  }
  for (const child of Object.values(node)) normalize(child)
}
normalize(schema)

// Compile one definition at a time. Named references remain named across serde's two
// directions, including inline enum variants, nullable values and shared Rust aliases.
function namedReferences(key, value) {
  if (value?.$ref) return { tsType: value.$ref.split('/').at(-1) }
  return value
}
async function definition(name, body) {
  const standalone = JSON.parse(JSON.stringify(body, namedReferences))
  if (body['x-handle']) {
    const target = standalone.tsType ?? standalone.allOf?.[0]?.tsType
    if (!target) throw new Error('Missing Rust handle representation for ' + name)
    return 'export type ' + name + ' = ' + target + ' & { readonly [handleKind]: "' + name + '" }\n'
  }
  return compile(standalone, name, { bannerComment: '', additionalProperties: false, style: { semi: false, singleQuote: true } })
}
function methodType(node, prefix = '') {
  if (node.$ref) return prefix + node.$ref.split('/').at(-1)
  if (node.type === 'array') return 'Array<' + methodType(node.items, prefix) + '>'
  if (node.type === 'integer') return 'number'
  if (['null', 'string'].includes(node.type)) return node.type
  if (node.tsType === 'Uint8Array') return node.tsType
  throw new Error('Unsupported Rust method signature: ' + JSON.stringify(node))
}
const declarations = [header, 'declare const handleKind: unique symbol\n']
for (const [name, body] of Object.entries(input)) declarations.push(await definition(name, body))
declarations.push('export declare namespace Output {')
for (const [name, body] of Object.entries(output)) {
  declarations.push((await definition(name, body)).trimEnd().replace(/^/gm, '  '))
}
declarations.push('}\n')
for (const name of names.filter(name => !(name in input) && name !== 'OperationOutput')) {
  declarations.push('export type ' + name + ' = Output.' + name)
}
declarations.push(`export type OperationOutput<T> = Omit<Output.OperationOutput, 'value'> & { value: T }
export type EngineResult<T> = OperationOutput<T> | { error: Output.EngineError }

export interface WasmEngine {
  free(): void`)
for (const [method, { parameters, result }] of methods) {
  const args = parameters.map(([name, type]) => name.replace(/_(\w)/g, (_, c) => c.toUpperCase()) + ': ' + methodType(type))
  declarations.push('  ' + method + '(' + args.join(', ') + '): EngineResult<' + methodType(result, 'Output.') + '>')
}
declarations.push('}\n', 'export const operationNames = ' + JSON.stringify(methods.map(([name]) => name)) + ' as const\n')
declarations.push('export interface ContractTypes {', ...names.map(name => '  ' + name + ': ' + (name === 'OperationOutput' ? 'Output.OperationOutput' : name)), '}')
declarations.push("export { isContract } from './validation.js'\n")
writeFileSync(new URL('contracts.ts', dest), declarations.join('\n'))

for (const [method, { parameters, result }] of methods) {
  const items = parameters.filter(([, param]) => !param.tsType).map(([, param]) => param)
  input['args_' + method] = { type: 'array', items, minItems: items.length, maxItems: items.length }
  output['result_' + method] = { allOf: [
    { $ref: '#/definitions/OperationOutput' }, { type: 'object', properties: { value: result } },
  ] }
}
// One definition per line keeps generated diffs local to individual contracts.
for (const [direction, definitions] of [['input', input], ['output', output]]) {
  const lines = Object.entries(definitions).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)
    .map(([key, value]) => '    ' + JSON.stringify(key) + ': ' + JSON.stringify(value))
  writeFileSync(new URL(direction + '.schema.json', dest), '{\n  "definitions": {\n' + lines.join(',\n') + '\n  }\n}\n')
}
