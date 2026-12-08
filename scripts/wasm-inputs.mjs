import { createHash } from 'node:crypto'
import { lstatSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

export const bindingNames = ['idmlflow.js', 'idmlflow_bg.wasm', 'idmlflow.d.ts', 'idmlflow_bg.wasm.d.ts']
const digest = data => createHash('sha256').update(data).digest('hex')

export function compilerInputsDigest(root) {
  // Keep the Cargo context in sync with wasm.Dockerfile.dockerignore.
  const paths = ['rust/Cargo.toml', 'rust/Cargo.lock', 'rust/rust-toolchain.toml',
    'scripts/build-wasm.mjs', 'scripts/wasm-inputs.mjs', 'scripts/wasm.Dockerfile', 'scripts/wasm.Dockerfile.dockerignore']
  function walk(path) {
    for (const item of readdirSync(join(root, path), { withFileTypes: true })) {
      const name = path + '/' + item.name
      if (item.isDirectory()) walk(name)
      else if (item.isFile()) paths.push(name)
      else throw Error('Expected regular compiler input: ' + name)
    }
  }
  walk('rust/crates')
  const inputs = paths.sort().map(path => {
    if (!lstatSync(join(root, path)).isFile()) throw Error('Expected regular compiler input: ' + path)
    return { path, sha256: digest(readFileSync(join(root, path))) }
  })
  return digest(JSON.stringify(inputs))
}

export function readVerifiedBindings(root, directory, manifest) {
  if (compilerInputsDigest(root) !== manifest.compilerInputsSha256)
    throw Error('WASM compiler inputs differ from the committed asset manifest')
  if (Object.keys(manifest.files).length !== bindingNames.length) throw Error('Unexpected binding inventory')
  return new Map(bindingNames.map(name => {
    const path = join(directory, name)
    const pin = manifest.files[name]
    const stat = lstatSync(path)
    if (!pin || !stat.isFile() || stat.size !== pin.bytes) throw Error('Unexpected binding: ' + name)
    const bytes = readFileSync(path)
    if (bytes.length !== pin.bytes || digest(bytes) !== pin.sha256) throw Error('Unexpected binding: ' + name)
    return [name, bytes]
  }))
}
