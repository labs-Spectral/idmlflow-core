import { afterAll, beforeAll, describe, expect, test } from 'vitest'
import { execFileSync, spawnSync } from 'node:child_process'
import { cpSync, mkdtempSync, writeFileSync, readFileSync, mkdirSync, rmSync, symlinkSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { createHash } from 'node:crypto'
import { gzipSync, gunzipSync } from 'node:zlib'

const sha = (bytes: Buffer | string) => createHash('sha256').update(bytes).digest('hex')
const sri = (bytes: Buffer | string) => 'sha512-' + createHash('sha512').update(bytes).digest('base64')
const publicName = '@spectral_labs/idmlflow'
const registry = 'https://registry.npmjs.org/'
const cli = (args: string[]) =>
  execFileSync(process.execPath, ['scripts/verify-sdk.mjs', ...args], { stdio: 'pipe' })
const notices = mkdtempSync(join(tmpdir(), 'sdk-notices-'))
beforeAll(async () => {
  // Generate the actual dependency notices without building the IDML binary.
  const { build } = await import('vite')
  for (const [worker, entry] of [['worker', 'src/generated/validation.ts'], ['pandoc', 'src/pandoc/worker.ts']]) {
    await build({ configFile: false, logLevel: 'silent', build: {
      outDir: join(notices, worker), target: 'es2022', license: { fileName: 'DEPENDENCIES.md' },
      lib: { entry, formats: ['es'], fileName: () => 'bundle.js' },
    } })
  }
  const current = join(notices, 'collected')
  execFileSync('python3', ['scripts/sdk-notices.py', current])
  // Synthetic archives through 0.4.0 predate the scoped link parser. Their verifier
  // independently pins the original cargo.json and the complete license inventory.
  const historical = join(notices, 'through-0.4.0')
  cpSync(current, historical, { recursive: true })
  const inventory = join(historical, 'cargo.json')
  const crates = JSON.parse(readFileSync(inventory, 'utf8')) as { name: string, version: string }[]
  for (const crate of crates.filter(crate => crate.name === 'iri-string')) {
    rmSync(join(historical, 'cargo', crate.name + '-' + crate.version), { recursive: true })
  }
  writeFileSync(inventory, JSON.stringify(crates.filter(crate => crate.name !== 'iri-string'), null, 2) + '\n')
}, 60_000)
afterAll(() => rmSync(notices, { recursive: true, force: true }))

const imageVersions = ['0.3.0', '0.4.0', '0.5.0', '0.6.0', '0.6.1', '0.6.2']

function fixture({
  brokenExport = false, license = 'AGPL-3.0-only', schema = 1, changes = {},
  exportChanges = {}, extraPath = '', version = '0.1.4', omit = '', alter = '',
  noticeSet = ['0.1.4', '0.2.0', '0.3.0', '0.4.0'].includes(version) ? 'through-0.4.0' : 'collected',
} = {}) {
  const root = mkdtempSync(join(tmpdir(), 'sdk-check-'))
  const manifest = join(root, `idmlflow-sdk-${version}.json`),
    archive = join(root, `idmlflow-sdk-${version}.tgz`)
  const pkg = join(root, 'package')
  const entries = {
    '.': 'index',
    './contracts': 'generated/contracts',
    './wasm-url': 'wasm/url',
    './worker': 'worker/runtime',
    './pandoc': 'pandoc/port',
    './node': 'node/index',
    ...(imageVersions.includes(version) ? { './images': 'images/index' } : {}),
  }
  const exports = Object.fromEntries(
    Object.entries(entries).map(([name, entry]) => [
      name,
      { types: './dist/' + entry + '.d.ts', import: './dist/' + entry + '.js' },
    ]),
  )
  if (brokenExport) exports['./node'].types = './dist/missing-node.d.ts'
  const legacy = {
    name: '@labs-spectral/idmlflow',
    version,
    type: 'module',
    license,
    private: true,
    engines: { node: '>=22' },
    dependencies: {},
    exports,
  }
  const deps = schema === 1 ? legacy : {
    name: publicName,
    version,
    type: 'module',
    license,
    engines: { node: '>=22' },
    repository: { type: 'git', url: 'git+https://github.com/labs-Spectral/idmlflow-core.git' },
    publishConfig: { access: 'public', registry },
    exports: { ...exports, './wasm': { types: './wasm/idmlflow.d.ts', import: './wasm/idmlflow.js' }, ...exportChanges },
    dependencies: {
      '@bjorn3/browser_wasi_shim': '0.3.0', '@cfworker/json-schema': '4.1.1', '@zip.js/zip.js': '2.25.1',
      parse5: '7.3.0', saxes: '6.0.0',
    },
    ...changes,
  }
  const files: Record<string, [string, string]> = {
    'package.json': ['package', JSON.stringify(deps)],
    LICENSE: ['notice', readFileSync('LICENSE', 'utf8')],
    'README.md': ['notice', 'Archive verifier fixture'],
    'dist/index.js': ['javascript', 'export {}'],
    'dist/settings.json': ['metadata', '{ "sample": "archived value" }\n'],
    'dist/index.d.ts': ['declaration', 'export {}'],
    'dist/worker/idml.worker.js': ['idml-worker', 'export {}'],
    'dist/pandoc/pandoc.worker.js': ['pandoc-worker', 'export {}'],
    'dist/node/pandoc-helper.js': ['node-helper', 'export {}'],
    'wasm/idmlflow.js': ['wasm-glue', 'export {}'],
    'wasm/idmlflow_bg.wasm': ['rust-wasm', 'binary'],
  }
  for (const entry of Object.values(entries)) {
    files['dist/' + entry + '.js'] = ['javascript', 'export {}']
    files['dist/' + entry + '.d.ts'] = ['declaration', 'export {}']
  }
  files['wasm/idmlflow.d.ts'] = ['declaration', 'export {}']
  files['wasm/idmlflow_bg.wasm.d.ts'] = ['declaration', 'export {}']
  for (const [path, [, data]] of Object.entries(files)) {
    mkdirSync(join(pkg, path, '..'), { recursive: true })
    writeFileSync(join(pkg, path), data)
  }
  cpSync(join(notices, noticeSet), join(pkg, 'notices'), { recursive: true })
  cpSync('src/pandoc/upstream', join(pkg, 'dist/pandoc/upstream'), { recursive: true })
  if (imageVersions.includes(version)) {
    cpSync('src/images/upstream', join(pkg, 'dist/images/upstream'), { recursive: true })
    cpSync('src/images/asset-manifest.json', join(pkg, 'dist/images/asset-manifest.json'))
    for (const folder of ['images', 'node'])
      writeFileSync(join(pkg, 'dist', folder, 'images.worker.js'), 'self.onmessage = () => {}')
  }
  for (const name of ['worker', 'pandoc']) {
    const dest = join(pkg, 'dist', name, 'upstream')
    mkdirSync(dest, { recursive: true })
    cpSync(join(notices, name, 'DEPENDENCIES.md'), join(dest, 'DEPENDENCIES.md'))
  }
  if (omit) rmSync(join(pkg, omit))
  if (alter) writeFileSync(join(pkg, alter), 'altered contents')
  const inventory: { path: string; role: string; bytes: number; sha256: string }[] =
    JSON.parse(execFileSync('python3', ['scripts/sdk-archive.py', 'pack', pkg, archive], { encoding: 'utf8' }))
  if (extraPath) {
    // Add an otherwise valid-looking member without asking the packer's path policy to admit it.
    const extra = join(root, 'extra.tgz')
    execFileSync('python3', ['-c', `
import io, sys, tarfile
with tarfile.open(sys.argv[1]) as source, tarfile.open(sys.argv[2], 'w:gz', format=tarfile.USTAR_FORMAT) as target:
    for member in source:
        target.addfile(member, source.extractfile(member))
    member = tarfile.TarInfo('package/' + sys.argv[3])
    member.size = len(b'export {}')
    target.addfile(member, io.BytesIO(b'export {}'))
`, archive, extra, extraPath])
    writeFileSync(archive, readFileSync(extra))
    inventory.push({ path: extraPath, bytes: 9, sha256: sha('export {}'), role: 'javascript' })
  }
  const bytes = readFileSync(archive)
  const meta = {
    schemaVersion: schema,
    sdkVersion: version,
    engineVersion: version,
    wasmBindgenVersion: '0.2.108',
    source: {
      revision: 'a'.repeat(imageVersions.includes(version) ? 64 : 40),
      inputs: [{ path: 'src/index.ts', sha256: sha('source') }],
      sha256: sha(JSON.stringify([{ path: 'src/index.ts', sha256: sha('source') }])),
    },
    channel: 'unpublished',
    archive: { name: `idmlflow-sdk-${version}.tgz`, assetId: null, bytes: bytes.length, sha256: sha(bytes),
      ...(schema === 2 ? { integrity: sri(bytes) } : {}) },
    ...(schema === 2 ? { npm: null } : {}),
    inventory,
    textSnapshot: inventory.map((f) => f.path).filter((p) => p !== 'wasm/idmlflow_bg.wasm').sort(),
    binary: 'wasm/idmlflow_bg.wasm',
  }
  writeFileSync(manifest, JSON.stringify(meta))
  return { root, archive, manifest, meta, pkg, args: [manifest, archive] }
}

function published(f: ReturnType<typeof fixture>, assetId = 42) {
  const modern = f.meta.schemaVersion === 2
  return {
    ...f.meta,
    channel: modern ? 'npm+github-release' : 'github-release',
    archive: { ...f.meta.archive, assetId },
    ...(modern ? { npm: { registry, name: publicName, version: f.meta.sdkVersion, integrity: f.meta.archive.integrity } } : {}),
  }
}

describe('SDK archive and existing cache', () => {
  test('cached_archive_glue_and_wasm_are_rehashed', () => {
    const f = fixture()
    try {
      const args = [...f.args, '--cache', f.pkg]
      expect(() => cli(args)).not.toThrow()
      for (const file of ['wasm/idmlflow.js', 'wasm/idmlflow_bg.wasm']) {
        const path = join(f.pkg, file),
          original = readFileSync(path)
        writeFileSync(path, 'corrupt')
        expect(() => cli(args)).toThrow()
        writeFileSync(path, original)
      }
      writeFileSync(join(f.pkg, 'unlisted'), 'extra')
      expect(() => cli(args)).toThrow()
      writeFileSync(f.archive, 'corrupt')
      expect(() => cli(f.args)).toThrow()
    } finally {
      rmSync(f.root, { recursive: true, force: true })
    }
  })
  test('missing_manifest_asset_fails_closed', () => {
    const f = fixture()
    try {
      expect(() => cli([...f.args, '--published'])).toThrow(/missing published release asset/)
      writeFileSync(f.manifest, JSON.stringify({ ...f.meta, channel: 'github-release' }))
      expect(() => cli([...f.args, '--published'])).toThrow(/missing published release asset/)
      writeFileSync(
        f.manifest,
        JSON.stringify({ ...f.meta, archive: { ...f.meta.archive, sha256: '0'.repeat(64) } }),
      )
      expect(() => cli(f.args)).toThrow()
    } finally {
      rmSync(f.root, { recursive: true, force: true })
    }
  })
  test.each([1, 2])('schema %i extracts full, binary and reproducible text deliveries', (schema) => {
    const f = fixture({ schema })
    try {
      const text = join(f.root, 'vendor'),
        assets = join(f.root, 'public')
      cli([...f.args, '--snapshot', text])
      cli([...f.args, '--binary', assets])
      const full = join(f.root, 'full')
      const verified = JSON.parse(cli([...f.args, '--full', full]).toString())
      expect(verified.package.name).toBe(schema === 1 ? '@labs-spectral/idmlflow' : publicName)
      expect(verified).toMatchObject({ schemaVersion: schema, channel: 'unpublished' })
      expect(readFileSync(join(text, 'wasm/idmlflow.js'), 'utf8')).toBe('export {}')
      expect(() => readFileSync(join(text, 'wasm/idmlflow_bg.wasm'))).toThrow()
      expect(readFileSync(join(assets, 'idmlflow_bg.wasm'), 'utf8')).toBe('binary')
      expect(readFileSync(join(full, 'wasm/idmlflow_bg.wasm'))).toEqual(readFileSync(join(assets, 'idmlflow_bg.wasm')))
      const repeat = join(f.root, 'repeat')
      cli([...f.args, '--snapshot', repeat])
      for (const member of f.meta.textSnapshot)
        expect(readFileSync(join(repeat, member))).toEqual(readFileSync(join(text, member)))
    } finally {
      rmSync(f.root, { recursive: true, force: true })
    }
  }, 30_000) // Includes four verifier processes and complete snapshot readback.
})

test('verifies the schema-2 0.2.0 candidate and published pair', () => {
  const f = fixture({ schema: 2, version: '0.2.0' })
  try {
    expect(JSON.parse(cli(f.args).toString())).toMatchObject({
      schemaVersion: 2, channel: 'unpublished', package: { name: publicName, version: '0.2.0' },
    })
    const manifest = JSON.stringify(published(f))
    writeFileSync(f.manifest, manifest)
    expect(JSON.parse(cli([...f.args, '--published', '--manifest-sha256', sha(manifest)]).toString()))
      .toMatchObject({ schemaVersion: 2, channel: 'npm+github-release', package: { version: '0.2.0' } })
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

const imageMembers = [
  'dist/images/images.worker.js', 'dist/node/images.worker.js', 'dist/images/asset-manifest.json',
  'dist/images/upstream/LICENSE', 'dist/images/upstream/NOTICE', 'dist/images/upstream/README.md',
]

test.each(imageVersions)('schema-2 %s retains the image members in both deliveries and only the engine in binary hydration', version => {
  const f = fixture({ schema: 2, version })
  try {
    for (const [flag, directory] of [['--full', 'full'], ['--snapshot', 'snapshot']]) {
      const output = join(f.root, directory)
      cli([...f.args, flag, output])
      for (const name of imageMembers)
        expect(readFileSync(join(output, name))).toEqual(readFileSync(join(f.pkg, name)))
    }
    const assets = join(f.root, 'binary')
    cli([...f.args, '--binary', assets])
    expect(readFileSync(join(assets, 'idmlflow_bg.wasm'), 'utf8')).toBe('binary')
    writeFileSync(f.manifest, JSON.stringify(published(f)))
    const verified = JSON.parse(cli([...f.args, '--published']).toString())
    expect(Object.keys(verified.package.exports)).toHaveLength(8)
    expect(verified.package.exports['./images']).toEqual({
      types: './dist/images/index.d.ts', import: './dist/images/index.js',
    })
    expect(f.meta.inventory.filter(row => row.path.endsWith('.wasm')).map(row => row.path))
      .toEqual(['wasm/idmlflow_bg.wasm'])
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test.each([
  ['0.4.0', 'collected'],
  ['0.5.0', 'through-0.4.0'],
  ['0.6.0', 'through-0.4.0'],
  ['0.6.1', 'through-0.4.0'],
  ['0.6.2', 'through-0.4.0'],
])('%s rejects another release’s Cargo notice inventory', (version, noticeSet) => {
  const f = fixture({ schema: 2, version, noticeSet })
  try { expect(() => cli(f.args)).toThrow(/required notice: notices\/cargo.json/) }
  finally { rmSync(f.root, { recursive: true, force: true }) }
})

test.each([
  { omit: 'notices/cargo/iri-string-0.7.10/LICENSE-APACHE.txt' },
  { alter: 'notices/cargo/iri-string-0.7.10/LICENSE-MIT.txt' },
])('0.5.0 rejects a repacked archive with a missing or altered iri-string license %#', change => {
  const f = fixture({ schema: 2, version: '0.5.0', ...change })
  try { expect(() => cli(f.args)).toThrow(/incomplete or altered dependency notices/) }
  finally { rmSync(f.root, { recursive: true, force: true }) }
})

describe.each(imageVersions)('%s image archive contract', version => {
  test.each(imageMembers)('rejects a missing or corrupted image member %s', path => {
    const f = fixture({ schema: 2, version, omit: path })
    try { expect(() => cli(f.args)).toThrow(/missing|altered required/) }
    finally { rmSync(f.root, { recursive: true, force: true }) }
    if (!path.endsWith('.worker.js')) {
      const changed = fixture({ schema: 2, version, alter: path })
      try { expect(() => cli(changed.args)).toThrow(/altered required/) }
      finally { rmSync(changed.root, { recursive: true, force: true }) }
    } else {
      const changed = fixture({ schema: 2, version })
      try {
        writeFileSync(join(changed.pkg, path), 'corrupted worker')
        expect(() => cli([...changed.args, '--cache', changed.pkg])).toThrow(/corrupt cache/i)
      } finally { rmSync(changed.root, { recursive: true, force: true }) }
    }
  })

  test.each([
    { exportChanges: { './images': { types: './dist/node/index.d.ts', import: './dist/node/index.js' } } },
    { changes: { dependencies: { '@imagemagick/magick-wasm': '0.0.46' } } },
    { changes: { devDependencies: { '@imagemagick/magick-wasm': '0.0.46' } } },
  ])('rejects an altered image export or dependency inventory %#', change => {
    const f = fixture({ schema: 2, version, ...change })
    try { expect(() => cli(f.args)).toThrow(/public SDK (exports|dependencies|package fields)/) }
    finally { rmSync(f.root, { recursive: true, force: true }) }
  })
})

test.each([[1, '0.2.0'], [1, '0.3.0'], [1, '0.4.0'], [1, '0.5.0'], [1, '0.6.0'], [1, '0.6.1'], [1, '0.6.2'], [2, '0.4.1'], [2, '0.2.1']] as const)(
  'rejects unsupported schema %i release %s', (schema, version) => {
    const f = fixture({ schema, version })
    try { expect(() => cli(f.args)).toThrow(/unsupported SDK release/) }
    finally { rmSync(f.root, { recursive: true, force: true }) }
  },
)

test('schema-2 archives and legacy archives cannot exchange schema or release channel', () => {
  const legacy = fixture()
  const modern = fixture({ schema: 2 })
  try {
    writeFileSync(modern.manifest, JSON.stringify({ ...modern.meta, schemaVersion: 1 }))
    expect(() => cli(modern.args)).toThrow(/SDK package identity/)
    const record = { ...legacy.meta, schemaVersion: 2, npm: null,
      archive: { ...legacy.meta.archive, integrity: sri(readFileSync(legacy.archive)) } }
    writeFileSync(legacy.manifest, JSON.stringify(record))
    expect(() => cli(legacy.args)).toThrow(/SDK package identity/)
    writeFileSync(modern.manifest, JSON.stringify({ ...published(modern), channel: 'github-release' }))
    expect(() => cli([...modern.args, '--published'])).toThrow(/published release asset/)
  } finally {
    for (const { root } of [legacy, modern]) rmSync(root, { recursive: true, force: true })
  }
})

test.each([
  ['private package', { private: true }, /public SDK package fields/],
  ['different repository', { repository: { type: 'git', url: 'git+https://github.com/other/idmlflow-core.git' } }, /public SDK repository/],
  ['restricted access', { publishConfig: { access: 'restricted', registry } }, /publishConfig/],
  ['different registry', { publishConfig: { access: 'public', registry: 'https://registry.invalid/' } }, /publishConfig/],
  ['extra publication settings', { publishConfig: { access: 'public', registry, tag: 'latest' } }, /publishConfig/],
] as const)('rejects a validly repacked schema-2 archive with %s', (_, changes, diagnostic) => {
  const f = fixture({ schema: 2, changes })
  try { expect(() => cli(f.args)).toThrow(diagnostic) }
  finally { rmSync(f.root, { recursive: true, force: true }) }
})

test.each([
  { './wasm': { types: './wasm/idmlflow_bg.wasm.d.ts', import: './wasm/idmlflow.js' } },
  { './wasm': { types: './wasm/idmlflow.d.ts', import: './dist/index.js' } },
  { './node': { types: './wasm/idmlflow.d.ts', import: './wasm/idmlflow.js' } },
])('rejects a public export pointing at the wrong required member (%j)', (exportChanges) => {
  const f = fixture({ schema: 2, exportChanges })
  try { expect(() => cli(f.args)).toThrow(/public SDK exports/) }
  finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('rejects unrelated JavaScript outside dist even in a consistently pinned public archive', () => {
  const f = fixture({ schema: 2, extraPath: 'wasm/other.js' })
  try { expect(() => cli(f.args)).toThrow(/unexpected package path: wasm\/other.js/) }
  finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('requires canonical SRI of the same archive bytes and npm receipt on a published manifest', () => {
  const f = fixture({ schema: 2 })
  try {
    expect(() => cli([...f.args, '--published'])).toThrow(/published release asset/)
    const release = published(f)
    const verifyRecord = (record: object, diagnostic: RegExp) => {
      const data = JSON.stringify(record)
      writeFileSync(f.manifest, data)
      const target = join(f.root, 'unverified')
      expect(() => cli([...f.args, '--published', '--manifest-sha256', sha(data), '--full', target]))
        .toThrow(diagnostic)
      expect(() => readFileSync(join(target, 'package.json'))).toThrow(/ENOENT/)
    }
    verifyRecord(published(f, 0), /published release asset/)
    verifyRecord({ ...release, npm: undefined }, /npm observations/)
    verifyRecord({ ...release, npm: { ...release.npm, version: '0.1.3' } }, /npm observations/)
    verifyRecord({ ...release, npm: { ...release.npm, integrity: sri('unrelated') } }, /npm observations/)
    const integrity = sri('different bytes')
    verifyRecord({ ...release, npm: { ...release.npm, integrity }, archive: { ...release.archive, integrity } },
      /archive integrity differs/)
    writeFileSync(f.manifest, JSON.stringify(release))
    expect(JSON.parse(cli([...f.args, '--published']).toString()).channel).toBe('npm+github-release')
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test.each([1, 2])('schema %i admits the publication workflow as a source input only when publishable', (schema) => {
  const f = fixture({ schema })
  try {
    const putSource = (path: string) => {
      const inputs = [{ path, sha256: sha('source') }]
      writeFileSync(f.manifest, JSON.stringify({ ...f.meta,
        source: { ...f.meta.source, inputs, sha256: sha(JSON.stringify(inputs)) } }))
    }
    putSource('.github/workflows/publish.yml')
    if (schema === 2) expect(() => cli(f.args)).not.toThrow()
    else expect(() => cli(f.args)).toThrow(/invalid SDK path component/)
    putSource('.github/workflows/publish-preview.yml')
    expect(() => cli(f.args)).toThrow(/invalid SDK path component/)
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test.each([[1, '0.1.4'], [2, '0.1.4'], [2, '0.2.0'], [2, '0.3.0'], [2, '0.4.0'], [2, '0.5.0'], [2, '0.6.0'], [2, '0.6.1'], [2, '0.6.2']] as const)(
  'schema %i acquires pinned release %s and rechecks the shared cache', async (schema, version) => {
  const script = '../scripts/verify-sdk.mjs'
  const { acquireSdk } = await import(new URL(script, import.meta.url).href)
  const f = fixture({ schema, version })
  const directories: string[] = []
  try {
    const manifestData = Buffer.from(JSON.stringify(published(f)))
    const manifestAsset = {
      id: 41,
      name: `idmlflow-sdk-${version}.json`,
      size: manifestData.length,
      state: 'uploaded',
    }
    const archiveAsset = { id: 42, name: f.meta.archive.name, size: f.meta.archive.bytes, state: 'uploaded' }
    const release = { tag_name: `idmlflow-v${version}`, draft: false, assets: [manifestAsset, archiveAsset] }
    const bytes = readFileSync(f.archive)
    let loads = 0
    const config = {
      version,
      manifestSha256: sha(manifestData),
      cacheDir: join(f.root, 'acquired'),
      release: async () => release,
      download: async (id: number) => {
        loads++
        return id === 41 ? manifestData : bytes
      },
    }
    await expect(acquireSdk({ ...config, release: async () => null })).rejects.toThrow(/release/)
    await expect(
      acquireSdk({ ...config, release: async () => ({ ...release, assets: [manifestAsset] }) }),
    ).rejects.toThrow(/asset/)
    await expect(acquireSdk({ ...config, manifestSha256: sha('another manifest') })).rejects.toThrow(/digest/)
    await expect(acquireSdk({ ...config, release: async () => ({
      ...release, assets: [manifestAsset, { ...archiveAsset, id: 43 }],
    }) })).rejects.toThrow(/asset and manifest disagree/)
    const acquired = await acquireSdk(config)
    directories.push(acquired.directory)
    const first = loads
    // Each consumer owns bytes independent from the shared cache and other acquisitions.
    const second = await acquireSdk(config)
    directories.push(second.directory)
    expect(loads).toBe(first)
    expect(acquired.archive).not.toEqual(second.archive)
    expect(second.directory.startsWith(config.cacheDir)).toBe(false)
    writeFileSync(join(config.cacheDir, f.meta.archive.name), 'wrong')
    expect(readFileSync(acquired.archive)).toEqual(bytes)
    expect(readFileSync(second.archive)).toEqual(bytes)
    await expect(acquireSdk(config)).rejects.toThrow(/archive/)
  } finally {
    for (const dir of directories) rmSync(dir, { recursive: true, force: true })
    rmSync(f.root, { recursive: true, force: true })
  }
})

test.each(['extra', 'missing', 'duplicate', 'link', 'altered'])(
  'refuses %s tar member before extraction',
  (kind) => {
    const f = fixture()
    try {
      const altered = join(f.root, 'mutated.tgz')
      execFileSync('python3', [
        '-c',
        `import gzip,io,sys,tarfile
from pathlib import Path
source,dest,kind=sys.argv[1:]
with tarfile.open(source) as src, tarfile.open(dest,'w:gz',format=tarfile.USTAR_FORMAT) as dst:
 for member in src:
  data=src.extractfile(member).read()
  if member.name=='package/wasm/idmlflow.js':
   if kind=='missing':continue
   if kind=='altered':data=b'x'*len(data)
   if kind=='duplicate':dst.addfile(member,io.BytesIO(data))
   if kind=='link':
    member.type=tarfile.SYMTYPE;member.linkname='idmlflow_bg.wasm';member.size=0
  dst.addfile(member,io.BytesIO(data))
 if kind=='extra':dst.addfile(tarfile.TarInfo('package/extra.txt'))
# Keep exactly the required end-of-archive blocks so an oversized padding
# check does not mask the member-level regression this fixture exercises.
with tarfile.open(dest) as t:
 list(t);end=t.offset
path=Path(dest)
path.write_bytes(gzip.compress(gzip.decompress(path.read_bytes())[:end+1024],mtime=0))
`,
        f.archive,
        altered,
        kind,
      ])
      const bytes = readFileSync(altered)
      writeFileSync(f.archive, bytes)
      writeFileSync(
        f.manifest,
        JSON.stringify({
          ...f.meta,
          archive: { ...f.meta.archive, bytes: bytes.length, sha256: sha(bytes) },
        }),
      )
      const target = join(f.root, 'output')
      expect(() => cli([...f.args, '--full', target])).toThrow(/member/)
      expect(() => readFileSync(join(target, 'package.json'))).toThrow()
    } finally {
      rmSync(f.root, { recursive: true, force: true })
    }
  },
)

test('refuses an SDK whose declared public entry lacks its installed types', () => {
  const f = fixture({ brokenExport: true })
  try {
    expect(() => cli(f.args)).toThrow(/export/)
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test.each([0, 512, 1023])(
  'requires two complete USTAR termination blocks (%i bytes supplied)',
  (endBytes) => {
    const f = fixture()
    try {
      const end = Number(
        execFileSync('python3', [
          '-c',
          'import sys,tarfile; t=tarfile.open(sys.argv[1]); list(t); print(t.offset)',
          f.archive,
        ]),
      )
      const bytes = gzipSync(gunzipSync(readFileSync(f.archive)).subarray(0, end + endBytes))
      writeFileSync(f.archive, bytes)
      writeFileSync(
        f.manifest,
        JSON.stringify({
          ...f.meta,
          archive: { ...f.meta.archive, bytes: bytes.length, sha256: sha(bytes) },
        }),
      )
      expect(() => cli(f.args)).toThrow(/framing/)
    } finally {
      rmSync(f.root, { recursive: true, force: true })
    }
  },
)
test('verification applies an external pin to the manifest bytes consumed', () => {
  const f = fixture()
  try {
    const pin = sha(readFileSync(f.manifest))
    expect(JSON.parse(cli([...f.args, '--manifest-sha256', pin]).toString()).verifiedMembers).toBe(
      f.meta.inventory.length,
    )
    expect(() => cli([...f.args, '--manifest-sha256', '0'.repeat(64)])).toThrow(/manifest digest/)
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test('an explicitly supplied manifest pin must be a complete SHA-256', () => {
  const f = fixture()
  try {
    expect(JSON.parse(cli(f.args).toString()).verifiedMembers).toBe(f.meta.inventory.length)
    const correct = sha(readFileSync(f.manifest))
    expect(() => cli([...f.args, '--manifest-sha256', '', '--manifest-sha256', correct])).toThrow(/manifest digest/)
    for (const pin of ['', 'abc', 'g'.repeat(64), '0'.repeat(63), '0'.repeat(65)]) {
      expect(() => cli([...f.args, '--manifest-sha256', pin])).toThrow(/manifest digest/)
    }
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test.each([['sha1', 40], ['sha256', 64]] as const)('archive admission verifies complete lowercase %s Git revisions', (format, oidLength) => {
  const f = fixture()
  try {
    const verifyRevision = (revision: string) => {
      writeFileSync(f.manifest, JSON.stringify({ ...f.meta, source: { ...f.meta.source, revision } }))
      return JSON.parse(cli(f.args).toString()).source.revision
    }
    const root = join(f.root, 'source')
    mkdirSync(join(root, 'src'), { recursive: true })
    writeFileSync(join(root, 'src/index.ts'), 'source')
    const git = (...args: string[]) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim()
    git('init', '-q', '--object-format=' + format)
    git('add', 'src/index.ts')
    git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Source fixture')
    const revision = git('rev-parse', 'HEAD')
    expect(revision).toHaveLength(oidLength)
    expect(verifyRevision(revision)).toBe(revision)
    for (const malformed of [revision.slice(0, -1), revision + 'a', 'A' + revision.slice(1),
      'g' + revision.slice(1), revision + '\n', '0'.repeat(oidLength)]) {
      expect(() => verifyRevision(malformed)).toThrow(/invalid source identity/)
    }
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test('a SHA-1-width value cannot replace a SHA-256 source or archive digest', () => {
  const f = fixture()
  try {
    for (const [update, diagnostic] of [
      [{ source: { ...f.meta.source, sha256: f.meta.source.sha256.slice(0, 40) } }, /invalid source identity/],
      [{ source: { ...f.meta.source, inputs: [{ ...f.meta.source.inputs[0], sha256: 'a'.repeat(40) }] } }, /invalid source digest/],
      [{ archive: { ...f.meta.archive, sha256: f.meta.archive.sha256.slice(0, 40) } }, /invalid archive pin/],
      [{ inventory: [{ ...f.meta.inventory[0], sha256: 'a'.repeat(40) }, ...f.meta.inventory.slice(1)] }, /invalid member pin/],
    ] as const) {
      writeFileSync(f.manifest, JSON.stringify({ ...f.meta, ...update }))
      expect(() => cli(f.args)).toThrow(diagnostic)
    }
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test('a verifier launched through a preserved directory symlink emits a verified member receipt', () => {
  const f = fixture()
  try {
    const alias = join(f.root, 'bin')
    symlinkSync(resolve('scripts'), alias, 'dir')
    const node = process.env.IDMLFLOW_VERIFIER_NODE ?? process.execPath
    const args = ['--preserve-symlinks-main', join(alias, 'verify-sdk.mjs'), ...f.args]
    const result = spawnSync(node, args, { encoding: 'utf8' })
    expect(result.status).toBe(0)
    expect(result.stdout).not.toBe('')
    expect(JSON.parse(result.stdout).verifiedMembers).toBe(f.meta.inventory.length)
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test('SDK verifier CLI validates both inputs on the selected supported Node host', () => {
  const f = fixture()
  const node = process.env.IDMLFLOW_VERIFIER_NODE ?? process.execPath
  const run = () => spawnSync(node, ['scripts/verify-sdk.mjs', ...f.args], { encoding: 'utf8' })
  try {
    const valid = run()
    expect(valid.status).toBe(0)
    expect(JSON.parse(valid.stdout).verifiedMembers).toBe(f.meta.inventory.length)
    writeFileSync(f.manifest, '{}')
    const invalid = run()
    expect(invalid.status).not.toBe(0)
    expect(invalid.stderr).toContain('invalid versions')
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test('requires plain regular USTAR records for an otherwise equivalent annotated archive', () => {
  const f = fixture()
  try {
    const output = join(f.root, 'annotated.tgz')
    execFileSync('python3', [
      '-c',
      `
import sys,tarfile
with tarfile.open(sys.argv[1]) as src, tarfile.open(sys.argv[2],"w:gz",format=tarfile.PAX_FORMAT,pax_headers={"comment":"fixture"}) as dst:
 for row in src: dst.addfile(row,src.extractfile(row))
`,
      f.archive,
      output,
    ])
    const bytes = readFileSync(output)
    writeFileSync(f.archive, bytes)
    writeFileSync(
      f.manifest,
      JSON.stringify({ ...f.meta, archive: { ...f.meta.archive, bytes: bytes.length, sha256: sha(bytes) } }),
    )
    expect(() => cli(f.args)).toThrow(/USTAR member framing/)
  } finally {
    rmSync(f.root, { recursive: true, force: true })
  }
})

test.each([
  ['notices/LICENSE-property-map.txt', 'omit', /required notice/],
  ['notices/LICENSE-idml2xml-frontend.txt', 'omit', /required notice/],
  ['notices/LICENSE-W3C-document-2023.html', 'omit', /required notice/],
  ['dist/pandoc/upstream/PANDOC-COPYING.md', 'omit', /required notice/],
  ['notices/registry/saxes-6.0.0/LICENSE-saxes.txt', 'omit', /dependency notices/],
  ['notices/rust-licenses/MIT.txt', 'alter', /dependency notices/],
  ['LICENSE', 'alter', /required notice/],
  ['notices/NOTICE.md', 'alter', /required notice/],
] as const)('rejects %s when both archive and manifest reflect the %s operation', (path, change, diagnostic) => {
  const f = fixture()
  try {
    const file = join(f.pkg, path)
    if (change === 'omit') rmSync(file)
    else writeFileSync(file, Buffer.concat([readFileSync(file), Buffer.from('changed')]))
    rmSync(f.archive)
    const inventory: typeof f.meta.inventory = JSON.parse(execFileSync('python3', [
      'scripts/sdk-archive.py', 'pack', f.pkg, f.archive,
    ], { encoding: 'utf8' }))
    const bytes = readFileSync(f.archive)
    writeFileSync(f.manifest, JSON.stringify({
      ...f.meta, inventory, textSnapshot: inventory.map(row => row.path).filter(path => path !== f.meta.binary).sort(),
      archive: { ...f.meta.archive, bytes: bytes.length, sha256: sha(bytes) },
    }))
    expect(() => cli(f.args)).toThrow(diagnostic)
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('accepts the named UTF-8 source fixture and rejects hidden or traversing archive paths', () => {
  const f = fixture()
  try {
    const checkSource = (path: string) => {
      const inputs = [{ path, sha256: sha('source') }]
      writeFileSync(f.manifest, JSON.stringify({ ...f.meta,
        source: { ...f.meta.source, inputs, sha256: sha(JSON.stringify(inputs)) } }))
      return () => cli(f.args)
    }
    const sourceOnly = ['.github/workflows/ci.yml', '.github/ISSUE_TEMPLATE/bug.md',
      '.github/PULL_REQUEST_TEMPLATE.md', 'tests/fixtures/synthetic/styles/Stories/Récit.xml']
    for (const path of sourceOnly) expect(checkSource(path)).not.toThrow()
    for (const path of ['.github/other.yml', '../outside', 'bad/Récit.xml']) {
      expect(checkSource(path)).toThrow(/invalid SDK path component/)
    }
    for (const path of [...sourceOnly, '../outside']) {
      writeFileSync(f.manifest, JSON.stringify({ ...f.meta, inventory: [...f.meta.inventory, { ...f.meta.inventory[0], path }] }))
      expect(() => cli(f.args)).toThrow(/invalid SDK path component/)
    }
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('rejects an actual archive containing the schema 2 source-only release workflow', () => {
  const f = fixture({ schema: 2 })
  try {
    const original = join(f.root, 'original.tgz')
    writeFileSync(original, readFileSync(f.archive))
    execFileSync('python3', ['-c', [
      'import io, sys, tarfile',
      'with tarfile.open(sys.argv[1], "r:gz") as original, tarfile.open(sys.argv[2], "w:gz", format=tarfile.USTAR_FORMAT) as archive:',
      '    for item in original: archive.addfile(item, original.extractfile(item))',
      '    member = tarfile.TarInfo("package/.github/workflows/publish.yml")',
      '    member.size = 5',
      '    archive.addfile(member, io.BytesIO(b"bad!!"))',
    ].join('\n'), original, f.archive])
    const bytes = readFileSync(f.archive)
    writeFileSync(f.manifest, JSON.stringify({
      ...f.meta, archive: { ...f.meta.archive, bytes: bytes.length, sha256: sha(bytes),
        integrity: sri(bytes) },
    }))
    expect(() => cli(f.args)).toThrow(/unexpected tar member: package\/\.github\/workflows\/publish.yml/)
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('archive admission rejects empty, oversized and nonregular manifests before decoding', () => {
  const f = fixture()
  try {
    writeFileSync(f.manifest, '')
    expect(() => cli(f.args)).toThrow(/invalid file size or type/)
    writeFileSync(f.manifest, Buffer.alloc(4 * 1024 ** 2 + 1))
    expect(() => cli(f.args)).toThrow(/invalid file size or type/)
    rmSync(f.manifest)
    mkdirSync(f.manifest)
    expect(() => cli(f.args)).toThrow(/invalid file size or type|IsADirectoryError/)
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('archive admission checks SDK, engine and generator versions independently', () => {
  const f = fixture()
  try {
    for (const [update, diagnostic] of [
      [{ sdkVersion: '9.9.9' }, /SDK and engine versions differ/],
      [{ engineVersion: '9.9.9' }, /unsupported SDK release/],
      [{ wasmBindgenVersion: '9.9.9' }, /binding generator/],
    ] as const) {
      writeFileSync(f.manifest, JSON.stringify({ ...f.meta, ...update }))
      expect(() => cli(f.args)).toThrow(diagnostic)
    }
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('changing the package grant fails even when the tarball and manifest agree', () => {
  const f = fixture({ license: 'MIT' })
  try { expect(() => cli(f.args)).toThrow(/package license/) }
  finally { rmSync(f.root, { recursive: true, force: true }) }
})

test('source checker rejects stale JSON in a repacked, hash-consistent delivery', async () => {
  const f = fixture()
  try {
    const sourcePath = 'src/settings.json'
    const source = '{"sample":"current value"}'
    mkdirSync(join(f.root, 'src'))
    writeFileSync(join(f.root, sourcePath), source)
    const inputs = [{ path: sourcePath, sha256: sha(source) }]
    writeFileSync(f.manifest, JSON.stringify({ ...f.meta, source: { ...f.meta.source, inputs, sha256: sha(JSON.stringify(inputs)) } }))
    const verified = JSON.parse(cli([...f.args, '--metadata']).toString())
    expect(verified.metadata).toEqual({ 'dist/settings.json': { sample: 'archived value' } })
    const assets = { wasmBindgenVersion: verified.wasmBindgenVersion,
      files: Object.fromEntries(f.meta.inventory.filter(row => row.path.startsWith('wasm/'))
        .map(row => [row.path.slice(5), { bytes: row.bytes, sha256: row.sha256 }])) }
    const script = new URL('../scripts/check-delivery.mjs', import.meta.url)
    const { checkPackagedSource } = await import(script.href)
    expect(() => checkPackagedSource(verified, verified.package, assets, f.root)).toThrow(/SDK JSON differs: dist\/settings.json/)
  } finally { rmSync(f.root, { recursive: true, force: true }) }
})
