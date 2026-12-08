import { expect, test } from 'vitest'
import { validatePandocAst } from '../../src/pandoc/port.js'

export const budget = { maxInputBytes: 100_000, maxOutputBytes: 1_000_000, maxDepth: 80, maxNodes: 5000, maxFiles: 4 }
const doc = (blocks: unknown[], meta = {}) => ({ 'pandoc-api-version': [1, 23, 1, 1], meta, blocks })
const attr = ['table', ['layout'], [['custom-style', 'Table']]]
const str = { t: 'Str', c: 'Été' }
const paragraph = { t: 'Para', c: [str] }
const cell = [attr, { t: 'AlignDefault' }, 1, 2, [paragraph]]
const rows = [[attr, [cell]]]
const table = [attr, [[str], [paragraph]], [[{ t: 'AlignLeft' }, { t: 'ColWidth', c: 0.25 }]],
  [attr, rows], [[attr, 1, rows, rows]], [attr, rows]]
const ordered = [[4, { t: 'UpperAlpha' }, { t: 'TwoParens' }], [[paragraph, paragraph]]]

test('rejects_unknown_ast_node', () => {
  expect(() => validatePandocAst(doc([{ t: 'Para', c: [{ t: 'Mark', c: [] }] }]), budget)).toThrow()
  expect(() => validatePandocAst(doc([{ t: 'Null' }]), budget)).toThrow()
})
test('validates the nested table, list, citation, metadata and figure grammar', () => {
  const citation = { citationId: 'b', citationMode: { t: 'AuthorInText' }, citationHash: -1,
    citationNoteNum: 0, citationPrefix: [str], citationSuffix: [] }
  const nodes = [{ t: 'Table', c: table }, { t: 'OrderedList', c: ordered },
    { t: 'DefinitionList', c: [[[str], [[paragraph]]]] },
    { t: 'Figure', c: [attr, [null, []], [paragraph]] },
    { t: 'Plain', c: [{ t: 'Cite', c: [[citation], []] }] }]
  expect(() => validatePandocAst(doc(nodes, { details: { t: 'MetaMap', c: { list: { t: 'MetaList',
    c: [{ t: 'MetaString', c: 'a' }, { t: 'MetaBlocks', c: [paragraph] }] } } } }), budget)).not.toThrow()
  for (const invalid of [
    { t: 'Table', c: [...table.slice(0, 4), [[attr, '1', rows, rows]], table[5]] },
    { t: 'Table', c: [...table.slice(0, 5), [attr, [[attr, [[attr, { t: 'AlignDefault' }, 1, []]]]]]] },
    { t: 'OrderedList', c: [ordered[0], [paragraph]] },
    { t: 'Plain', c: [{ t: 'Cite', c: [[{ ...citation, citationMode: { t: 'InlineMath' } }], []] }] },
    { t: 'HorizontalRule', c: [] }, { t: 'constructor' },
  ]) expect(() => validatePandocAst(doc([invalid]), budget)).toThrow()
  expect(() => validatePandocAst(doc([], { raw: 'not typed' }), budget)).toThrow()
})
test('bounds depth, nodes and exact serialized UTF-8 size', () => {
  const value = doc([paragraph])
  const size = Buffer.byteLength(JSON.stringify(value))
  expect(() => validatePandocAst(value, { ...budget, maxInputBytes: size })).not.toThrow()
  for (const limit of [{ maxInputBytes: size - 1 }, { maxDepth: 2 }, { maxNodes: 4 }, { maxNodes: Infinity }]) {
    expect(() => validatePandocAst(value, { ...budget, ...limit })).toThrow()
  }
})

test('rejects payloads absent from the serialized JSON', () => {
  const hidden = Object.defineProperty({ t: 'Plain', extra: [] }, 'c', { value: [], enumerable: false })
  expect(() => validatePandocAst(doc([hidden]), budget)).toThrow()
})

test('uses the signed wasm32 Int range for Pandoc integer fields', () => {
  function fixture(n: number) {
    return doc([{ t: 'OrderedList', c: [[n, { t: 'Decimal' }, { t: 'Period' }], [[paragraph]]] },
      { t: 'Header', c: [n, attr, []] }, { t: 'Table', c: [...table.slice(0, 4), [[attr, n, [], []]], table[5]] }])
  }
  for (const n of [-2147483648, 2147483647]) expect(() => validatePandocAst(fixture(n), budget)).not.toThrow()
  for (const n of [-2147483649, 2147483648]) expect(() => validatePandocAst(fixture(n), budget)).toThrow()
})

test('a snapshot rejects sparse arrays and accessors without invoking getters', () => {
  let accessed = false
  const trap = Object.defineProperty({}, 't', { enumerable: true, get() { accessed = true; return 'HorizontalRule' } })
  expect(() => validatePandocAst(doc([trap]), budget)).toThrow()
  expect(() => validatePandocAst(doc(new Array(1)), budget)).toThrow()
  expect(accessed).toBe(false)
})
