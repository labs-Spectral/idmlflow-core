import { bindingNames, compilerInputsDigest } from './wasm-inputs.mjs'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const manifest = readFileSync(join(root, 'rust/crates/wasm/Cargo.toml'), 'utf8')
const pinned = /^wasm-bindgen = "=(\d+\.\d+\.\d+)"$/m.exec(manifest)?.[1]
if (!pinned || execFileSync('wasm-bindgen', ['--version'], { encoding: 'utf8' }).trim() !== 'wasm-bindgen ' + pinned) {
  throw new Error('Install the pinned wasm-bindgen-cli ' + pinned + ' with cargo install --locked')
}

const compilerInputsSha256 = compilerInputsDigest(root)
const out = join(root, 'wasm')
mkdirSync(out, { recursive: true })
const compiled = mkdtempSync(join(tmpdir(), 'idmlflow-wasm-'))
try {
  execFileSync('docker', ['buildx', 'build', '--platform', 'linux/amd64',
    '--file', join(root, 'scripts/wasm.Dockerfile'), '--output', 'type=local,dest=' + compiled,
    join(root, 'rust')], { stdio: 'inherit' })
  execFileSync('wasm-bindgen', [
    '--target', 'web', '--omit-default-module-path', '--remove-name-section', '--remove-producers-section',
    '--out-name', 'idmlflow', '--out-dir', out, join(compiled, 'idmlflow_wasm.wasm'),
  ], { stdio: 'inherit' })
} finally {
  rmSync(compiled, { recursive: true, force: true })
}
const glue = readFileSync(join(out, 'idmlflow.js'), 'utf8')
if (!glue.includes('initSync') || glue.includes('idmlflow_bg.wasm')) {
  throw new Error('Unexpected wasm-bindgen web glue or static reference to the binary')
}
const files = Object.fromEntries(bindingNames.map(name => {
  const bytes = readFileSync(join(out, name))
  return [name, { bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') }]
}))
if (compilerInputsDigest(root) !== compilerInputsSha256) throw Error('Compiler inputs changed during build')
const assets = { compilerInputsSha256, wasmBindgenVersion: pinned, target: 'web', files }
writeFileSync(join(root, 'src/wasm/asset-manifest.json'), JSON.stringify(assets, null, 2) + '\n')
console.log(JSON.stringify(assets))
