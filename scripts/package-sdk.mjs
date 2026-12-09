import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
  renameSync,
} from 'node:fs'
import { createSdkOutput, existingOutputPaths } from './sdk-output.mjs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { sourceInventory, checkWorkingInputs } from './sdk-source-paths.mjs'
import { readVerifiedBindings } from './wasm-inputs.mjs'
import { checkDelivery, sdkPackage } from './check-delivery.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const run = (command, args, opts = {}) => execFileSync(command, args, { cwd: root, ...opts })
const git = (...args) => run('git', args, { encoding: 'utf8' }).trimEnd()
const sha = (bytes) => createHash('sha256').update(bytes).digest('hex')
const json = (path) => JSON.parse(readFileSync(join(root, path)))
const [outputPath, option, provided, ...extra] = process.argv.slice(2)
if (option !== undefined && (option !== '--verified-wasm' || !provided || extra.length) ||
    outputPath?.startsWith('--')) throw Error('Usage: package-sdk.mjs [OUTPUT [--verified-wasm DIRECTORY]]')
const pkg = json('package.json'),
  manifest = json('src/wasm/asset-manifest.json')
const stagedPackage = sdkPackage(pkg)
const engineVersion = /^version = "(\d+\.\d+\.\d+)"/m.exec(
  readFileSync(join(root, 'rust/crates/wasm/Cargo.toml'), 'utf8'),
)[1]
if (engineVersion !== '0.2.0' || pkg.version !== engineVersion) throw Error('Unsupported SDK version')
const name = 'idmlflow-sdk-' + engineVersion
const output = outputPath ?? join(root, 'delivery')
const filenames = [name + '.tgz', name + '.json']
const check = createSdkOutput(root, output, filenames, stage => {
  const source = sourceInventory(root)
  checkWorkingInputs(root, source, existingOutputPaths(output, filenames))
  if (run('pnpm', ['--version'], { encoding: 'utf8' }).trim() !== pkg.packageManager.split('@').pop())
    throw Error('Unexpected pnpm version')
  if (provided) {
    const outputs = readVerifiedBindings(root, resolve(provided), manifest)
    // TypeScript and the browser Worker bundler resolve the generated glue from
    // wasm/. Install only complete, verified snapshots, replacing each file atomically.
    const local = join(root,'wasm')
    mkdirSync(local,{recursive:true})
    const stage = mkdtempSync(join(local,'.verified-'))
    try {
      for (const [name,bytes] of outputs) writeFileSync(join(stage,name),bytes)
      for (const name of outputs.keys()) renameSync(join(stage,name),join(local,name))
    } finally { rmSync(stage,{recursive:true,force:true}) }
  } else run(process.execPath, ['scripts/build-wasm.mjs'], { stdio: 'inherit' })
  if (git('diff', '--', 'src/wasm/asset-manifest.json'))
    throw Error('Built Rust asset differs from the committed source manifest')
  const packaged = join(stage, 'package')
  mkdirSync(packaged)
  run(process.execPath, ['scripts/build-package.mjs', join(packaged, 'dist')], { stdio: 'inherit' })
  for (const file of Object.keys(manifest.files)) {
    mkdirSync(join(packaged, 'wasm'), { recursive: true })
    cpSync(join(root, 'wasm', file), join(packaged, 'wasm', file))
  }
  for (const file of ['README.md', 'LICENSE', 'CONTRIBUTING.md', 'legal', 'docs/api.md'])
    cpSync(join(root, file), join(packaged, file), { recursive: true })
  const { version } = pkg
  writeFileSync(join(packaged, 'package.json'), JSON.stringify(stagedPackage, null, 2) + '\n')
  run('python3', ['scripts/sdk-notices.py', join(packaged, 'notices')])
  const [filename, manifestName] = filenames
  const archive = join(stage, filename), external = join(stage, manifestName)
  const inventory = JSON.parse(run('python3', ['scripts/sdk-archive.py', 'pack', packaged, archive]))
  const data = readFileSync(archive),
    binary = 'wasm/idmlflow_bg.wasm'
  const record = {
    schemaVersion: 2,
    sdkVersion: version,
    engineVersion,
    wasmBindgenVersion: manifest.wasmBindgenVersion,
    source,
    channel: 'unpublished',
    archive: { name: filename, assetId: null, bytes: data.length, sha256: sha(data),
      integrity: 'sha512-' + createHash('sha512').update(data).digest('base64') },
    npm: null,
    inventory,
    textSnapshot: inventory
      .map((f) => f.path)
      .filter((p) => p !== binary)
      .sort(),
    binary,
  }
  writeFileSync(external, JSON.stringify(record, null, 2) + '\n')
  return checkDelivery(root, external, archive, ['--cache', packaged], output)
})
console.log(JSON.stringify({ output: realpathSync.native(output), archive: check.archive, revision: check.revision, members: check.members }))
