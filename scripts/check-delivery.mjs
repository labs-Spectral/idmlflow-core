import assert from 'node:assert/strict'
import { existsSync, readFileSync, realpathSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

// Resolve the tools beside this file even when Node preserves the launcher's symlink.
const scriptPath = realpathSync.native(fileURLToPath(import.meta.url))
const scriptUrl = pathToFileURL(scriptPath)
const { canonicalOutputPath, checkBuildSource, checkWorkingInputs } = await import(new URL('./sdk-source-paths.mjs', scriptUrl))
const { bindingNames, compilerInputsDigest } = await import(new URL('./wasm-inputs.mjs', scriptUrl))
const { verifySdk } = await import(new URL('./verify-sdk.mjs', scriptUrl))
const { existingOutputPaths, withExternalTemp } = await import(new URL('./sdk-output.mjs', scriptUrl))

export function sdkPackage(pkg, schemaVersion = 2) {
  assert.equal(pkg.private, true, 'Source package must set private: true')
  const { name, version, type, license, engines, exports: entries, dependencies } = pkg
  const common = { name, version, type, license, engines, exports: entries, dependencies }
  if (schemaVersion === 1) return { ...common, private: true }
  assert.equal(schemaVersion, 2, 'Unsupported SDK package schema')
  const { repository, publishConfig } = pkg
  return { ...common, repository, publishConfig }
}

export function checkPackagedSource(verified, pkg, assets, root) {
  assert.deepEqual(verified.package, sdkPackage(pkg, verified.schemaVersion), 'SDK package metadata differs from source')
  assert.equal(verified.wasmBindgenVersion, assets.wasmBindgenVersion, 'Binding generator version differs')
  const members = new Map(verified.inventory.map(row => [row.path, row]))
  const allowed = new Set(['package.json', 'dist/pandoc/pandoc.worker.js'])
  const bundledImageSources = new Set(['src/images/worker.ts', 'src/node/images-worker.ts', 'src/images/runtime.ts'])
  const hasImageWorkers = ['0.3.0', '0.4.0', '0.5.0', '0.6.0', '0.6.1', '0.6.2'].includes(pkg.version)
  if (hasImageWorkers) {
    for (const bundle of ['dist/images/images.worker.js', 'dist/node/images.worker.js']) {
      assert.ok(members.has(bundle), 'Missing SDK member: ' + bundle)
      allowed.add(bundle)
    }
  }
  for (const name of bindingNames) {
    allowed.add('wasm/' + name)
    const member = members.get('wasm/' + name)
    assert.ok(member && member.bytes === assets.files[name].bytes && member.sha256 === assets.files[name].sha256,
      'Binding member differs: ' + name)
  }
  for (const { path, sha256 } of verified.source.inputs) {
    if (path.endsWith('.ts') && path.startsWith('src/')) {
      if (hasImageWorkers && bundledImageSources.has(path)) continue
      const base = 'dist/' + path.slice(4, -3)
      for (const extension of ['.js', '.d.ts']) {
        allowed.add(base + extension)
        assert.ok(members.has(base + extension), 'Missing SDK member: ' + base + extension)
      }
    }
    if (['README.md', 'LICENSE', 'CONTRIBUTING.md', 'docs/api.md'].includes(path) ||
        ['legal/', 'notices/', 'src/pandoc/upstream/', 'src/images/upstream/'].some(prefix => path.startsWith(prefix))) {
      const dest = path.replace(/^src\//, 'dist/')
      allowed.add(dest)
      assert.equal(members.get(dest)?.sha256, sha256, 'Copied SDK member differs: ' + dest)
    }
    if (path.startsWith('src/') && path.endsWith('.json')) {
      const dest = 'dist/' + path.slice(4)
      allowed.add(dest)
      assert.ok(members.has(dest), 'Missing SDK metadata member: ' + dest)
      assert.deepEqual(verified.metadata[dest], JSON.parse(readFileSync(join(root, path))), 'SDK JSON differs: ' + dest)
    }
  }
  // The archive verifier independently pins each collected third-party notice.
  for (const row of verified.inventory) {
    assert.ok(row.role === 'notice' || allowed.has(row.path), 'Unexpected SDK member: ' + row.path)
  }
}

export function deliveryOutputFiles(manifest, archive, archiveName, outputDirectory) {
  const filenames = [archiveName, archiveName.slice(0, -4) + '.json']
  if (outputDirectory !== undefined) return existingOutputPaths(outputDirectory, filenames)
  const archivePath = canonicalOutputPath(archive)
  const pair = filenames.map(name => join(dirname(archivePath), name))
  return archivePath === pair[0] && canonicalOutputPath(manifest) === pair[1] ? pair : []
}

export function checkDelivery(root, manifest, archive, options = [], outputDirectory) {
  return withExternalTemp(root, () => {
    const verified = verifySdk(manifest, archive, ...options, '--metadata')
    checkBuildSource(root, verified.source)
    const outputFiles = deliveryOutputFiles(manifest, archive, verified.archive.name, outputDirectory)
    checkWorkingInputs(root, verified.source, outputFiles)
    const json = path => JSON.parse(readFileSync(join(root, path)))
    const assets = json('src/wasm/asset-manifest.json')
    assert.equal(assets.compilerInputsSha256, compilerInputsDigest(root), 'WASM compiler inputs differ')
    checkPackagedSource(verified, json('package.json'), assets, root)
    return { revision: verified.source.revision, sourceInputs: verified.source.inputs.length,
      archive: verified.archive, members: verified.verifiedMembers }
  })
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync.native(process.argv[1]) === scriptPath) {
  const [manifest, archive, ...extra] = process.argv.slice(2)
  if (!manifest || !archive || extra.length) throw Error('Usage: check-delivery.mjs MANIFEST ARCHIVE')
  console.log(JSON.stringify(checkDelivery(fileURLToPath(new URL('../', scriptUrl)), manifest, archive)))
}
