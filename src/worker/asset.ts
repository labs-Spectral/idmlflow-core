import manifest from '../wasm/asset-manifest.json' with { type: 'json' }

export async function acquireWasm(url?: string): Promise<Uint8Array> {
  if (!url) throw new Error('Expected an explicit WASM asset URL')
  const asset = new URL(url)
  if (!['https:', 'http:', 'blob:'].includes(asset.protocol)) throw new Error('Invalid WASM asset URL')
  const response = await fetch(asset)
  if (!response.ok || !response.body) throw new Error('WASM asset is unavailable')
  const expected = manifest.files['idmlflow_bg.wasm'].bytes
  const reader = response.body.getReader()
  const bytes = new Uint8Array(expected)
  let offset = 0
  try {
    while (true) {
      const { value, done } = await reader.read()
      if (done) break
      if (value.length > expected - offset) throw new Error('WASM asset exceeds manifest size')
      bytes.set(value, offset)
      offset += value.length
    }
    if (offset !== expected) throw new Error('WASM asset size differs from manifest')
    return bytes
  } catch (error) {
    await reader.cancel()
    throw error
  } finally {
    reader.releaseLock()
  }
}
