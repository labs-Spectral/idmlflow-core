import { sha256 } from '../sha256.js'
import manifest from './asset-manifest.json' with { type: 'json' }

Object.freeze(manifest.archive)
Object.freeze(manifest.wasm)
Object.freeze(manifest.glue)
Object.freeze(manifest.license)
Object.freeze(manifest.notice)
export const imageMagickAsset = Object.freeze(manifest)

export async function verifyImageWasm(bytes: Uint8Array<ArrayBuffer>) {
  if (bytes.byteLength !== manifest.wasm.bytes) throw new Error('ImageMagick WASM length differs from the pinned asset')
  if (await sha256(bytes) !== manifest.wasm.sha256) throw new Error('ImageMagick WASM SHA-256 differs from the pinned asset')
}
