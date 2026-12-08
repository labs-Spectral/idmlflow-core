// Internal-slot getters work across realms and ignore overridden tags and byteLength.
const typedArray = Object.getPrototypeOf(Uint8Array.prototype)
const tag = Object.getOwnPropertyDescriptor(typedArray, Symbol.toStringTag)!.get!
const length = Object.getOwnPropertyDescriptor(typedArray, 'byteLength')!.get!
const backing = Object.getOwnPropertyDescriptor(typedArray, 'buffer')!.get!
const offset = Object.getOwnPropertyDescriptor(typedArray, 'byteOffset')!.get!

export function byteViewLength(value: unknown): number | undefined {
  return tag.call(value) === 'Uint8Array' ? length.call(value) : undefined
}

/** Bind the admitted range before another accessor or shared grow changes a tracking view. */
export function fixedByteView(value: unknown): Uint8Array | undefined {
  const size = byteViewLength(value)
  if (size !== undefined) return new Uint8Array(backing.call(value), offset.call(value), size)
}
