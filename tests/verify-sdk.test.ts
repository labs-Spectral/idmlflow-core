import { afterAll, beforeAll, describe, expect, test } from 'vitest'
import { execFileSync, spawnSync } from 'node:child_process'
import { cpSync, mkdtempSync, writeFileSync, readFileSync, mkdirSync, rmSync, symlinkSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { createHash } from 'node:crypto'
import { gzipSync, gunzipSync } from 'node:zlib'

const sha = (bytes: Buffer | string) => createHash('sha256').update(bytes).digest('hex')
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
  execFileSync('python3', ['scripts/sdk-notices.py', join(notices, 'collected')])
}, 60_000)
afterAll(() => rmSync(notices, { recursive: true, force: true }))

function fixture(brokenExport = false, license = 'AGPL-3.0-only') {
  const root = mkdtempSync(join(tmpdir(), 'sdk-check-'))
  const manifest = join(root, 'idmlflow-sdk-0.1.4.json'),
    archive = join(root, 'idmlflow-sdk-0.1.4.tgz')
  const pkg = join(root, 'package')
  const entries = {
    '.': 'index',
    './contracts': 'generated/contracts',
    './wasm-url': 'wasm/url',
    './worker': 'worker/runtime',
    './pandoc': 'pandoc/port',
    './node': 'node/index',
  }
  const exports = Object.fromEntries(
    Object.entries(entries).map(([name, entry]) => [
      name,
      { types: './dist/' + entry + '.d.ts', import: './dist/' + entry + '.js' },
    ]),
  )
  if (brokenExport) exports['./node'].types = './dist/missing-node.d.ts'
  const deps = {
    name: '@labs-spectral/idmlflow',
    version: '0.1.4',
    type: 'module',
    license,
    private: true,
    engines: { node: '>=22' },
    dependencies: {},
    exports,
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
  cpSync(join(notices, 'collected'), join(pkg, 'notices'), { recursive: true })
  cpSync('src/pandoc/upstream', join(pkg, 'dist/pandoc/upstream'), { recursive: true })
  for (const name of ['worker', 'pandoc']) {
    const dest = join(pkg, 'dist', name, 'upstream')
    mkdirSync(dest, { recursive: true })
    cpSync(join(notices, name, 'DEPENDENCIES.md'), join(dest, 'DEPENDENCIES.md'))
  }
  const inventory: { path: string; role: string; bytes: number; sha256: string }[] =
    JSON.parse(execFileSync('python3', ['scripts/sdk-archive.py', 'pack', pkg, archive], { encoding: 'utf8' }))
  const contents = readFileSync(archive)
  const meta = {
    schemaVersion: 1,
    sdkVersion: '0.1.4',
    engineVersion: '0.1.4',
    wasmBindgenVersion: '0.2.108',
    source: {
      revision: 'a'.repeat(40),
      inputs: [{ path: 'src/index.ts', sha256: sha('source') }],
      sha256: sha(JSON.stringify([{ path: 'src/index.ts', sha256: sha('source') }])),
    },
    channel: 'unpublished',
    archive: { name: 'idmlflow-sdk-0.1.4.tgz', assetId: null, bytes: contents.length, sha256: sha(contents) },
    inventory,
    textSnapshot: inventory.map((f) => f.path).filter((p) => p !== 'wasm/idmlflow_bg.wasm').sort(),
    binary: 'wasm/idmlflow_bg.wasm',
  }
  writeFileSync(manifest, JSON.stringify(meta))
  return { root, archive, manifest, meta, pkg, args: [manifest, archive] }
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
  test('verified_release_extracts_reproducible_text_and_a_separate_host_binary', () => {
    const f = fixture()
    try {
      const text = join(f.root, 'vendor'),
        assets = join(f.root, 'public')
      cli([...f.args, '--snapshot', text])
      cli([...f.args, '--binary', assets])
      expect(readFileSync(join(text, 'wasm/idmlflow.js'), 'utf8')).toBe('export {}')
      expect(() => readFileSync(join(text, 'wasm/idmlflow_bg.wasm'))).toThrow()
      expect(readFileSync(join(assets, 'idmlflow_bg.wasm'), 'utf8')).toBe('binary')
      const repeat = join(f.root, 'repeat')
      cli([...f.args, '--snapshot', repeat])
      for (const member of f.meta.textSnapshot)
        expect(readFileSync(join(repeat, member))).toEqual(readFileSync(join(text, member)))
    } finally {
      rmSync(f.root, { recursive: true, force: true })
    }
  })
})

test('requires matching release inventory and rechecks an acquired cached archive', async () => {
  const script = '../scripts/verify-sdk.mjs'
  const { acquireSdk } = await import(new URL(script, import.meta.url).href)
  const f = fixture()
  const directories: string[] = []
  try {
    const manifestData = Buffer.from(
      JSON.stringify({ ...f.meta, channel: 'github-release', archive: { ...f.meta.archive, assetId: 42 } }),
    )
    const manifestAsset = {
      id: 41,
      name: 'idmlflow-sdk-0.1.4.json',
      size: manifestData.length,
      state: 'uploaded',
    }
    const archiveAsset = { id: 42, name: f.meta.archive.name, size: f.meta.archive.bytes, state: 'uploaded' }
    const release = { tag_name: 'idmlflow-v0.1.4', draft: false, assets: [manifestAsset, archiveAsset] }
    const bytes = readFileSync(f.archive)
    let loads = 0
    const config = {
      version: '0.1.4',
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
  const f = fixture(true)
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
  const f = fixture(false, 'MIT')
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
