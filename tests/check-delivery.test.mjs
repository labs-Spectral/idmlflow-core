import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, relative, resolve, sep } from 'node:path'
import test from 'node:test'

const hash = bytes => createHash('sha256').update(bytes).digest('hex')
const json = path => JSON.parse(readFileSync(path))

test('SDK and all first-party engine crates have the same release identity', () => {
  const version = json('package.json').version
  assert.equal(version, '0.5.0')
  const lock = readFileSync('rust/Cargo.lock', 'utf8').split('[[package]]')
  for (const name of ['cli', 'core', 'wasm']) {
    const entry = lock.find(block => block.startsWith('\nname = "idmlflow-' + name + '"\n'))
    assert.equal(entry?.match(/^version = "(.*?)"/m)?.[1], version)
    assert.equal(readFileSync('rust/crates/' + name + '/Cargo.toml', 'utf8').match(/^version = "(.*?)"/m)[1], version)
  }
})

for (const [format, oidLength] of [['sha1', 40], ['sha256', 64]]) {
  test(`standalone source inventory hashes committed ${format} files in path order`, async t => {
    const { sourceInventory, checkBuildSource } = await import('../scripts/sdk-source-paths.mjs')
    const root = mkdtempSync(join(tmpdir(), 'sdk-source-'))
    t.after(() => rmSync(root, { recursive: true, force: true }))
    const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim()
    const commit = () =>
      git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Source fixture')
    git('init', '-q', '--object-format=' + format)
    const inputs = ['.github/workflows/ci.yml', 'LICENSE', 'notices/current.txt', 'src/index.ts', 'tests/fixtures/synthetic/styles/Stories/Récit.xml']
      .map(path => {
        mkdirSync(join(root, dirname(path)), { recursive: true })
        writeFileSync(join(root, path), path)
        return { path, sha256: hash(path) }
      })
    git('add', '.')
    git('update-index', '--chmod=+x', 'src/index.ts')
    commit()
    writeFileSync(join(root, 'src/index.ts'), 'uncommitted change')
    writeFileSync(join(root, 'untracked.txt'), 'untracked source')
    const source = sourceInventory(root)
    assert.deepEqual(source.inputs, inputs)
    assert.equal(source.sha256, hash(JSON.stringify(inputs)))
    assert.equal(source.revision.length, oidLength)
    assert.equal(source.revision, git('rev-parse', 'HEAD'))
    checkBuildSource(root, source)
    assert.throws(() => checkBuildSource(root, { ...source, revision: source.revision.slice(0, -1) }), /source inventory/i)
    for (const changed of [inputs.slice(1), [...inputs].reverse(), [{ ...inputs[0], sha256: hash('other') }, ...inputs.slice(1)]]) {
      assert.throws(() => checkBuildSource(root, { ...source, inputs: changed, sha256: hash(JSON.stringify(changed)) }), /source inventory/i)
    }
    symlinkSync('LICENSE', join(root, 'linked-license'))
    git('add', 'linked-license')
    commit()
    assert.throws(() => sourceInventory(root), /regular source files/)
  })
}

test('checked binding directories require the current compiler inputs and all four committed output pins', async t => {
  const { compilerInputsDigest, readVerifiedBindings } = await import('../scripts/wasm-inputs.mjs')
  const root = mkdtempSync(join(tmpdir(), 'sdk-bindings-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const put = (path, data) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), data)
  }
  for (const path of ['rust/Cargo.toml', 'rust/Cargo.lock', 'rust/rust-toolchain.toml', 'rust/crates/example/src/lib.rs',
    'scripts/wasm.Dockerfile', 'scripts/wasm.Dockerfile.dockerignore', 'scripts/build-wasm.mjs', 'scripts/wasm-inputs.mjs']) put(path, path)
  const files = {}
  for (const name of ['idmlflow.js', 'idmlflow.d.ts', 'idmlflow_bg.wasm', 'idmlflow_bg.wasm.d.ts']) {
    put('wasm/' + name, name)
    files[name] = { bytes: Buffer.byteLength(name), sha256: hash(name) }
  }
  const assets = { files, compilerInputsSha256: compilerInputsDigest(root) }
  const read = metadata => readVerifiedBindings(root, join(root, 'wasm'), metadata)
  assert.equal(read(assets).size, 4)
  assert.throws(() => read({ files }), /compiler input/i)
  for (const name of Object.keys(files)) {
    put('wasm/' + name, 'x'.repeat(files[name].bytes))
    assert.throws(() => read(assets), /binding/i)
    put('wasm/' + name, name)
  }
  put('rust/crates/example/src/lib.rs', 'modified')
  assert.throws(() => read(assets), /compiler input/i)
})

test('delivery check binds package identity and each WASM member to the source', async () => {
  const { checkPackagedSource, sdkPackage } = await import('../scripts/check-delivery.mjs')
  const pkg = json('package.json')
  const assets = json('src/wasm/asset-manifest.json')
  const input = { path: 'README.md', sha256: hash('readme') }
  const copy = {
    name: '@spectral_labs/idmlflow', version: '0.5.0', type: 'module', license: 'AGPL-3.0-only',
    engines: { node: '>=22' }, exports: pkg.exports, dependencies: pkg.dependencies,
    repository: { type: 'git', url: 'git+https://github.com/labs-Spectral/idmlflow-core.git' },
    publishConfig: { access: 'public', registry: 'https://registry.npmjs.org/' },
  }
  const imagePaths = ['dist/images/images.worker.js', 'dist/node/images.worker.js']
  const imageSources = ['src/images/worker.ts', 'src/node/images-worker.ts', 'src/images/runtime.ts']
  const imageNotice = { path: 'src/images/upstream/NOTICE', sha256: hash('image notice') }
  const verified = { schemaVersion: 2,
    source: { inputs: [input, imageNotice, ...imageSources.map(path => ({ path, sha256: hash(path) }))] },
    package: copy, wasmBindgenVersion: assets.wasmBindgenVersion,
    inventory: [{ ...input }, ...Object.entries(assets.files).map(([name, pin]) => ({ path: 'wasm/' + name, ...pin })),
      ...imagePaths.map(path => ({ path, sha256: hash(path) })),
      { ...imageNotice, path: 'dist/images/upstream/NOTICE' }] }
  checkPackagedSource(verified, pkg, assets)
  const unguarded = { ...pkg, private: false }
  assert.throws(() => checkPackagedSource(verified, unguarded, assets), /source.*private/i)
  assert.throws(() => sdkPackage(unguarded), /source.*private/i)
  for (const row of verified.inventory) {
    if (imagePaths.includes(row.path)) continue
    const changed = structuredClone(verified)
    changed.inventory.find(item => item.path === row.path).sha256 = hash('changed')
    assert.throws(() => checkPackagedSource(changed, pkg, assets), /member/i)
  }
  for (const path of imagePaths) {
    const inventory = verified.inventory.filter(row => row.path !== path)
    assert.throws(() => checkPackagedSource({ ...verified, inventory }, pkg, assets), /missing SDK member/i)
  }
  const path = 'src/runtime-calibration.json'
  const dest = 'dist/runtime-calibration.json'
  const calibration = json(path)
  const checked = structuredClone(verified)
  checked.source.inputs.push({ path, sha256: hash(readFileSync(path)) })
  const checkJson = value => {
    const emitted = JSON.stringify(value, null, 4) + '\n'
    const member = { path: dest, bytes: Buffer.byteLength(emitted), sha256: hash(emitted), role: 'metadata' }
    return () => checkPackagedSource({ ...checked, metadata: { [dest]: value },
      inventory: [...checked.inventory, member] }, pkg, assets, process.cwd())
  }
  checkJson(calibration)()
  assert.throws(checkJson({ ...calibration, asset: hash('stale') }), /JSON.*differs/)
  const extra = structuredClone(verified)
  extra.inventory.push({ path: 'dist/unlisted.js', sha256: hash('surplus'), role: 'javascript' })
  assert.throws(() => checkPackagedSource(extra, pkg, assets), /unexpected SDK member/i)
  for (const patch of [
    { private: true },
    { dependencies: {} },
    { exports: { ...copy.exports, './wasm': copy.exports['./node'] } },
    { repository: { ...copy.repository, url: 'git+https://github.com/other/repo.git' } },
    { publishConfig: { ...copy.publishConfig, access: 'restricted' } },
  ]) {
    assert.throws(() => checkPackagedSource({ ...verified, package: { ...copy, ...patch } }, pkg, assets), /package metadata/i)
  }
})

test('delivery checker dispatches through a preserved file symlink', t => {
  const root = mkdtempSync(join(tmpdir(), 'delivery-cli-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const alias = join(root, 'check.mjs')
  symlinkSync(resolve('scripts/check-delivery.mjs'), alias)
  for (const script of [resolve('scripts/check-delivery.mjs'), alias]) {
    const result = spawnSync(process.execPath, ['--preserve-symlinks-main', script], { encoding: 'utf8' })
    assert.equal(result.status, 1)
    assert.match(result.stderr, /Usage: check-delivery.mjs MANIFEST ARCHIVE/)
  }
})

function outputCheckout(t) {
  const root = mkdtempSync(join(tmpdir(), 'sdk-output-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const git = (...args) => execFileSync('git', args, { cwd: root })
  git('init', '-q')
  writeFileSync(join(root, 'source.txt'), 'source')
  git('add', 'source.txt')
  git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Fixture')
  return { root, git }
}

test('an untracked SDK pair in a custom output directory permits clean repeats only', async t => {
  const { sourceInventory, checkWorkingInputs } = await import('../scripts/sdk-source-paths.mjs')
  const { root, git } = outputCheckout(t)
  const source = sourceInventory(root), output = join(root, 'sdk-output')
  const files = ['idmlflow-sdk-0.1.4.json', 'idmlflow-sdk-0.1.4.tgz'].map(file => join(output, file))
  checkWorkingInputs(root, source, files)
  const { createSdkOutput } = await import('../scripts/sdk-output.mjs')
  const filenames = files.map(path => basename(path))
  assert.throws(() => createSdkOutput(root, output, filenames, () => { throw Error('verification failed') }), /verification failed/)
  assert.equal(existsSync(output), false)
  for (let i = 0; i < 2; i++) {
    createSdkOutput(root, output, filenames, directory => {
      assert.ok(relative(realpathSync(root), realpathSync(directory)).startsWith('..' + sep), 'Candidate is inside source tree')
      for (const name of filenames) writeFileSync(join(directory, name), name)
      checkWorkingInputs(root, source, files)
    })
    for (const path of files) assert.equal(readFileSync(path, 'utf8'), basename(path))
    checkWorkingInputs(root, source, files)
  }
  assert.throws(() => createSdkOutput(root, output, filenames, directory => {
    for (const name of filenames) writeFileSync(join(directory, name), 'different')
  }), /different candidate/)
  for (const path of files) assert.equal(readFileSync(path, 'utf8'), basename(path))
  const extra = join(output, 'other.json')
  writeFileSync(extra, 'unrelated')
  assert.throws(() => checkWorkingInputs(root, source, files), /Commit the build inputs/)
  rmSync(extra)
  writeFileSync(join(root, 'source.txt'), 'dirty')
  assert.throws(() => checkWorkingInputs(root, source, files), /Commit the build inputs/)
  writeFileSync(join(root, 'source.txt'), 'source')
  git('add', 'sdk-output')
  assert.throws(() => checkWorkingInputs(root, source, files), /Commit the build inputs/)
})

test('candidate verification stays outside a checkout-local temporary directory', async t => {
  const { root } = outputCheckout(t)
  const { sourceInventory, checkWorkingInputs } = await import('../scripts/sdk-source-paths.mjs')
  const { createSdkOutput } = await import('../scripts/sdk-output.mjs')
  const source = sourceInventory(root)
  const output = join(root, 'built')
  const names = ['idmlflow-sdk-0.1.4.json', 'idmlflow-sdk-0.1.4.tgz']
  const external = mkdtempSync(join(tmpdir(), 'sdk-alias-'))
  t.after(() => rmSync(external, { recursive: true, force: true }))
  const nested = join(root, 'local-temp')
  mkdirSync(nested)
  symlinkSync(nested, join(external, 'tmp'), 'dir')
  const originalTemp = process.env.TMPDIR
  try {
    for (const location of [root, join(external, 'tmp')]) {
      process.env.TMPDIR = location
      createSdkOutput(root, output, names, candidate => {
        for (const name of names) writeFileSync(join(candidate, name), name)
        assert.ok(relative(realpathSync(root), realpathSync(candidate)).startsWith('..' + sep), 'Candidate is inside checkout')
        checkWorkingInputs(root, source, names.map(name => join(output, name)))
      })
      assert.equal(process.env.TMPDIR, location)
    }
  } finally {
    if (originalTemp === undefined) delete process.env.TMPDIR
    else process.env.TMPDIR = originalTemp
  }
})

test('an external directory alias designates only the same two regular checkout outputs', async t => {
  const { root } = outputCheckout(t)
  const { sourceInventory, checkWorkingInputs } = await import('../scripts/sdk-source-paths.mjs')
  const { createSdkOutput } = await import('../scripts/sdk-output.mjs')
  const source = sourceInventory(root)
  const external = mkdtempSync(join(tmpdir(), 'sdk-alias-'))
  t.after(() => rmSync(external, { recursive: true, force: true }))
  symlinkSync(root, join(external, 'checkout'), 'dir')
  const output = join(root, 'built'), alias = join(external, 'checkout/built')
  const names = ['idmlflow-sdk-0.1.4.json', 'idmlflow-sdk-0.1.4.tgz']
  const { deliveryOutputFiles } = await import('../scripts/check-delivery.mjs')
  const files = names.map(name => join(alias, name))
  for (let i = 0; i < 2; i++) {
    checkWorkingInputs(root, source, files)
    createSdkOutput(root, alias, names, candidate => {
      for (const name of names) writeFileSync(join(candidate, name), name)
      checkWorkingInputs(root, source, files)
    })
    const standalone = deliveryOutputFiles(join(output, names[0]), files[1], names[1])
    assert.equal(standalone.length, 2)
    checkWorkingInputs(root, source, standalone)
    assert.deepEqual(deliveryOutputFiles(join(external, names[0]), files[1], names[1]), [])
    assert.deepEqual(deliveryOutputFiles(join(output, 'other.json'), files[1], names[1]), [])
  }
  writeFileSync(join(alias, 'other.json'), 'extra')
  assert.throws(() => checkWorkingInputs(root, source, files), /Commit the build inputs/)
  rmSync(join(alias, 'other.json'))
  rmSync(files[0])
  symlinkSync(files[1], files[0])
  assert.throws(() => checkWorkingInputs(root, source, files), /Commit the build inputs/)
})

test('candidate placement follows the actual filesystem casing of the checkout', async t => {
  const { root } = outputCheckout(t)
  const { withExternalTemp } = await import('../scripts/sdk-output.mjs')
  const caseVariant = join(dirname(root), basename(root).toUpperCase())
  if (!existsSync(caseVariant)) {
    mkdirSync(caseVariant)
    t.after(() => rmSync(caseVariant, { recursive: true, force: true }))
  }
  const original = process.env.TMPDIR
  process.env.TMPDIR = caseVariant
  try {
    withExternalTemp(root, candidate => {
      const offset = relative(realpathSync.native(root), realpathSync.native(candidate))
      assert.ok(offset.startsWith('..' + sep), 'Candidate was created inside the physical checkout')
    })
  } finally {
    if (original === undefined) delete process.env.TMPDIR
    else process.env.TMPDIR = original
  }
})

test('output cleanliness follows directory identity while requiring the literal leaf name', async t => {
  const { root } = outputCheckout(t)
  const { sourceInventory, checkWorkingInputs } = await import('../scripts/sdk-source-paths.mjs')
  const { deliveryOutputFiles } = await import('../scripts/check-delivery.mjs')
  const source = sourceInventory(root), output = join(root, 'Artifacts'), variant = join(root, 'ARTIFACTS')
  mkdirSync(output)
  if (!existsSync(variant)) mkdirSync(variant)
  const archive = 'idmlflow-sdk-0.1.4.tgz', manifest = 'idmlflow-sdk-0.1.4.json'
  for (const name of [archive, manifest]) writeFileSync(join(output, name), name)
  if (realpathSync.native(output) === realpathSync.native(variant)) {
    const pair = deliveryOutputFiles(join(output, manifest), join(variant, archive), archive)
    assert.equal(pair.length, 2, 'A readable case-aliased pair was rejected')
    checkWorkingInputs(root, source, [join(variant, manifest), join(variant, archive)])
    assert.deepEqual(deliveryOutputFiles(join(output, manifest.toUpperCase()), join(variant, archive), archive), [])
  } else {
    assert.throws(() => checkWorkingInputs(root, source, [join(variant, manifest), join(variant, archive)]), /Commit the build inputs/)
    assert.deepEqual(deliveryOutputFiles(join(output, manifest), join(variant, archive), archive), [])
  }
})

test('standalone verification preserves the meaning of a directory symlink followed by dot-dot', async t => {
  const { root } = outputCheckout(t)
  const { sourceInventory, checkWorkingInputs } = await import('../scripts/sdk-source-paths.mjs')
  const { deliveryOutputFiles } = await import('../scripts/check-delivery.mjs')
  const source = sourceInventory(root)
  const physical = join(root, 'physical'), built = join(physical, 'built')
  mkdirSync(join(physical, 'nested'), { recursive: true })
  mkdirSync(built)
  const external = mkdtempSync(join(tmpdir(), 'sdk-dotdot-'))
  t.after(() => rmSync(external, { recursive: true, force: true }))
  const alias = join(external, 'alias')
  symlinkSync(join(physical, 'nested'), alias, 'dir')
  const archive = 'idmlflow-sdk-0.1.4.tgz', manifest = 'idmlflow-sdk-0.1.4.json'
  for (const name of [archive, manifest]) writeFileSync(join(built, name), name)
  // Keep ".." intact until the filesystem has followed the directory symlink.
  const archivePath = alias + sep + '..' + sep + 'built' + sep + archive
  assert.equal(readFileSync(archivePath, 'utf8'), archive)
  const pair = deliveryOutputFiles(join(built, manifest), archivePath, archive)
  assert.equal(pair.length, 2)
  checkWorkingInputs(root, source, pair)

  const aliasOutput = dirname(archivePath)
  const { createSdkOutput, existingOutputPaths } = await import('../scripts/sdk-output.mjs')
  createSdkOutput(root, aliasOutput, [archive, manifest], candidate => {
    for (const name of [archive, manifest]) writeFileSync(join(candidate, name), name)
    checkWorkingInputs(root, source, existingOutputPaths(aliasOutput, [archive, manifest]))
  })
  assert.equal(existsSync(join(external, 'built')), false, 'A lexical destination was created')
  assert.deepEqual(deliveryOutputFiles(join(built, manifest), archivePath, archive, aliasOutput), pair)
})
