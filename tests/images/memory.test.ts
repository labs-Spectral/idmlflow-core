import { describe, expect, test } from 'vitest'
import { boundWasmMemory } from '../../src/images/memory.js'

// A version 1 module with one 16 MiB memory exported as "m" and an original 4 GiB maximum.
const header = [0, 97, 115, 109, 1, 0, 0, 0]
const memory = [5, 7, 1, 1, 128, 2, 128, 128, 4]
const exported = [7, 5, 1, 1, 109, 2, 0]
const moduleBytes = (...body: number[]) => Uint8Array.from([...header, ...body])
const page = 65_536

describe('verified WASM memory layout', () => {
  test('rewrites only the defined maximum and refuses actual growth beyond the cap', async () => {
    const original = moduleBytes(...memory, ...exported)
    const bounded = boundWasmMemory(original, 257 * page)
    expect([...bounded]).toEqual([...header, 5, 6, 1, 1, 128, 2, 129, 2, ...exported])
    expect(original).toEqual(moduleBytes(...memory, ...exported))
    const instance = await WebAssembly.instantiate(await WebAssembly.compile(bounded))
    const heap = instance.exports.m as WebAssembly.Memory
    expect(heap.buffer.byteLength).toBe(256 * page)
    expect(heap.grow(1)).toBe(256)
    expect(() => heap.grow(1)).toThrow(RangeError)
    expect(heap.buffer.byteLength).toBe(257 * page)
  })

  test.each([
    ['missing memory', []],
    ['truncated section', memory.slice(0, -1)],
    ['duplicate section', [...memory, ...memory]],
    ['multiple defined memories', [5, 13, 2, ...memory.slice(3), ...memory.slice(3)]],
    ['imported memory', [2, 12, 1, 1, 109, 1, 109, 2, ...memory.slice(3), ...memory]],
    ['shared memory', [5, 7, 1, 3, ...memory.slice(4)]],
    ['memory64', [5, 7, 1, 5, ...memory.slice(4)]],
    ['unbounded memory', [5, 4, 1, 0, 128, 2]],
    ['wrong minimum', [5, 6, 1, 1, 0, 128, 128, 4]],
    ['wrong upstream maximum', [5, 6, 1, 1, 128, 2, 129, 2]],
    ['overflow in section length', [5, 128, 128, 128, 128, 16]],
    ['overlong varint', [5, 128, 128, 128, 128, 128, 0]],
  ] as const)('refuses %s', (_, body) => {
    expect(() => boundWasmMemory(moduleBytes(...body), 256 * page)).toThrow()
  })

  test.each([0, 16 * 1024 * 1024 - 1, 16 * 1024 * 1024 + 1, 65_537 * page])('refuses invalid heap cap %s', cap => {
    expect(() => boundWasmMemory(moduleBytes(...memory), cap)).toThrow()
  })
})
