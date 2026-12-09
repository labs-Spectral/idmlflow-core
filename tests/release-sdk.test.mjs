import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import * as sdk from '../scripts/release-sdk.mjs'

const repository = 'labs-Spectral/idmlflow-core'
const name = '@spectral_labs/idmlflow'
const registry = 'https://registry.npmjs.org/'
const tag = 'idmlflow-v0.1.4'
const commit = 'a'.repeat(64)
const version = '0.1.4'
const archivename = 'idmlflow-sdk-0.1.4.tgz'
const manifestname = 'idmlflow-sdk-0.1.4.json'
const files = Buffer.from('qualified fixture archive')
const hash = data => createHash('sha256').update(data).digest('hex')
const integrity = 'sha512-' + createHash('sha512').update(files).digest('base64')
const now = () => Date.parse('2026-12-08T09:00Z')
const ciPath = '.github/workflows/ci.yml'
const workflow = '.github/workflows/publish.yml'
const source = { repository, repositoryId: 11, tag, commit, version, runId: 25, attempt: 1 }
const zip = Buffer.from('CI fixture container')
const candidateManifest = {
  schemaVersion: 2, channel: 'unpublished', sdkVersion: version, engineVersion: version,
  source: { revision: commit }, archive: { name: archivename, sha256: hash(files), integrity, bytes: files.length, assetId: null },
  npm: null,
}

test('accepts stable tag versions and only complete immutable commit IDs', () => {
  assert.equal(sdk.tagVersion(tag), '0.1.4')
  for (const bad of ['v0.1.4', 'idmlflow-v0.1', 'idmlflow-v00.1.4', 'idmlflow-v0.1.4-rc.1', 'idmlflow-v0.1.4+2', tag + '\n'])
    assert.throws(() => sdk.tagVersion(bad), /stable/)
  for (const length of [40, 64]) assert.equal(sdk.isCommit('a'.repeat(length)), true)
  for (const bad of ['a'.repeat(39), 'b'.repeat(63), '0'.repeat(40), 'f'.repeat(64) + '\n'])
    assert.equal(sdk.isCommit(bad), false)
})

function checkout(overrides = {}) {
  return {
    repository, repositoryId: 11, tag, commit, runId: 25, attempt: 1,
    event: { repository: { id: 11, full_name: repository, fork: false }, ref: 'refs/tags/' + tag,
      deleted: false, created: true, forced: false, before: '0'.repeat(64), after: commit },
    pkg: { name, version, private: true }, engine: version, head: commit, remoteTag: commit,
    ancestor: true, clean: true, ...overrides,
  }
}
for (const [label, bad, expected] of [
  ['version tag', { tag: 'idmlflow-v0.1.3' }, /version/],
  ['SDK version', { pkg: { name, version: '0.1.3', private: true } }, /version/],
  ['engine version', { engine: '0.1.3' }, /version/],
  ['unmerged commit', { ancestor: false }, /main history/],
  ['different commit with identical source text', { head: 'b'.repeat(64) }, /commit/],
  ['moved tag', { remoteTag: 'b'.repeat(64) }, /commit/],
  ['fork', { repository: 'elsewhere/idmlflow-core' }, /repository/],
  ['forced event', { event: { ...checkout().event, forced: true } }, /tag push/],
  ['deleted event', { event: { ...checkout().event, deleted: true } }, /tag push/],
  ['dirty source', { clean: false }, /clean/],
]) test('rejects ' + label + ' before acquisition', () => assert.throws(() => sdk.validateSource(checkout(bad)), expected))

function ci() {
  const repo = { id: 11, full_name: repository, fork: false }
  const run = { id: 19, run_attempt: 2, workflow_id: 13, path: ciPath, head_sha: commit, head_branch: 'main',
    event: 'push', status: 'completed', conclusion: 'success', repository: repo, head_repository: repo }
  const jobs = ['classify', 'core', 'sdk', 'Required checks'].map((job, index) =>
    ({ name: job, run_id: 19, run_attempt: 2, head_sha: commit, id: 500 + index, status: 'completed', conclusion: 'success' }))
  const artifact = { id: 102, name: 'verified-sdk-2', expired: false, expires_at: '2026-12-09T00:00Z',
    size_in_bytes: zip.length, digest: 'sha256:' + hash(zip),
    workflow_run: { id: 19, repository_id: 11, head_repository_id: 11, head_sha: commit, head_branch: 'main' } }
  const gh = {
    branch: async () => ({ name: 'main', protected: true }),
    workflow: async () => ({ id: 13, path: ciPath }),
    runs: async () => [run],
    attempt: async () => run,
    jobs: async () => jobs,
    artifacts: async () => [artifact],
    artifact: async () => structuredClone(artifact),
    downloadArtifact: async () => zip,
  }
  return { gh, run, jobs, artifact, repo }
}
test('selects immutable run-attempt artifact from full manual CI on protected main', async () => {
  const { gh, run } = ci()
  run.event = 'workflow_dispatch'
  const result = await sdk.qualifiedArtifact(source, gh, now)
  assert.deepEqual(result.qualified, { workflowId: 13, runId: 19, attempt: 2, assetId: 102, artifactSha256: hash(zip),
    event: 'workflow_dispatch' })
  assert.deepEqual(result.zip, zip)
})
for (const [label, alter] of [
  ['different CI commit', ({ run }) => { run.head_sha = 'b'.repeat(64) }],
  ['CI from another repo', ({ run, repo }) => { run.repository = { ...repo, full_name: 'elsewhere/idmlflow-core' } }],
  ['CI head from a fork', ({ run, repo }) => { run.head_repository = { ...repo, fork: true } }],
  ['wrong workflow', ({ run }) => { run.path = '.github/workflows/other.yml' }],
  ['wrong workflow ID', ({ run }) => { run.workflow_id++ }],
  ['wrong branch', ({ run }) => { run.head_branch = 'topic' }],
  ['pull request event', ({ run }) => { run.event = 'pull_request' }],
  ['unprotected main', ({ gh }) => { gh.branch = async () => ({ name: 'main', protected: false }) }],
  ['unsuccessful attempt', ({ gh, run }) => { gh.attempt = async () => ({ ...run, conclusion: 'failure' }) }],
  ['skipped SDK', ({ jobs }) => { jobs[2].conclusion = 'skipped' }],
  ['missing required job', ({ jobs }) => { jobs.pop() }],
  ['missing attempt artifact', ({ artifact }) => { artifact.name = 'verified-sdk-1' }],
  ['duplicate attempt artifact', ({ gh, artifact }) => { gh.artifacts = async () => [artifact, { ...artifact, id: 103 }] }],
  ['expired attempt artifact', ({ artifact }) => { artifact.expires_at = '2026-12-01T00:00Z' }],
  ['artifact from another run', ({ artifact }) => { artifact.workflow_run.id++ }],
  ['artifact details differ from list', ({ gh, artifact }) => { gh.artifact = async () => ({ ...artifact, id: 105 }) }],
  ['artifact ZIP checksum divergence', ({ gh }) => { gh.downloadArtifact = async () => Buffer.from('altered') }],
]) test('rejects ' + label, async () => {
  const fixture = ci()
  alter(fixture)
  await assert.rejects(sdk.qualifiedArtifact(source, fixture.gh, now), /qualif|protected|artifact/i)
})

test('rejects a candidate manifest from a different commit with the same archive', () => {
  assert.throws(() => sdk.candidateIdentity(source, { ...candidateManifest, source: { revision: 'b'.repeat(64) } }, files), /source/)
})
test('rejects different archive bytes even when the candidate version and source match', () => {
  assert.throws(() => sdk.candidateIdentity(source, candidateManifest, Buffer.from('wrong archive')), /archive/)
})

function harness(t, version = '0.1.4') {
  const tag = 'idmlflow-v' + version
  const archivename = `idmlflow-sdk-${version}.tgz`
  const tarball = `${registry}@spectral_labs/idmlflow/-/idmlflow-${version}.tgz`
  const releaseSource = { ...source, tag, version }
  const manifest = { ...candidateManifest, sdkVersion: version, engineVersion: version,
    archive: { ...candidateManifest.archive, name: archivename } }
  const directory = mkdtempSync(join(tmpdir(), 'idmlflow-release-test-'))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const archive = join(directory, archivename)
  writeFileSync(archive, files)
  const seen = []
  const state = { version: null, latest: null, staging: null, attested: false, release: null, assets: new Map(),
    hidden: 0, ackLost: false, brokenAsset: null, wrongBytes: false, verified: false }
  const release = () => state.release && { ...state.release, assets: [...state.assets.values()].map(({ data, ...asset }) => asset) }
  const gh = {
    release: async () => release(),
    downloadAsset: async id => [...state.assets.values()].find(asset => asset.id === id).data,
    createDraft: async requestedTag => {
      seen.push('draft')
      assert.equal(requestedTag, tag)
      assert.equal(state.release, null)
      state.release = { id: 77, tag_name: tag, draft: true, prerelease: false }
    },
    upload: async (id, path, assetname) => {
      seen.push('upload:' + assetname)
      assert.equal(id, state.release.id)
      assert.equal(state.release.draft, true)
      assert.equal(state.assets.has(assetname), false)
      if (state.brokenAsset === assetname) throw Error('Upload interrupted')
      const data = readFileSync(path)
      state.assets.set(assetname, { id: 500 + state.assets.size, name: assetname, size: data.length, data, state: 'uploaded' })
    },
    publish: async id => {
      seen.push('mirror-public')
      assert.equal(id, state.release.id)
      assert.equal(state.assets.size, 3)
      state.release.draft = false
    },
  }
  const npm = {
    version: async requestedVersion => {
      assert.equal(requestedVersion, version)
      if (state.hidden > 0) { state.hidden--; return null }
      return state.version
    },
    download: async (url, bytes) => {
      assert.equal(url, tarball)
      assert.equal(bytes, files.length)
      return state.wrongBytes ? Buffer.from('x'.repeat(files.length)) : files
    },
    provenance: async () => state.attested ? { repository, tag, commit, runId: 25, attempt: 1, sha512: createHash('sha512').update(files).digest('hex') } : null,
    tags: async () => ({ latest: state.latest, staging: state.staging }),
    publish: async path => {
      seen.push('npm-public')
      assert.equal(state.verified, true)
      assert.equal(state.version, null)
      assert.equal(path, archive)
      assert.deepEqual(readFileSync(path), files)
      install()
      state.staging = version
      state.attested = true
      if (state.ackLost) throw Error('Acknowledgment lost')
    },
    promote: async next => {
      seen.push('latest')
      assert.equal(state.release.draft, false)
      assert.equal(next, version)
      state.latest = next
    },
  }
  function install() {
    state.version = { name, version, dist: { integrity, tarball }, _id: name + '@' + version }
  }
  function draft() {
    state.release = { id: 77, tag_name: tag, draft: true, prerelease: false }
  }
  function asset(filename, data) {
    state.assets.set(filename, { id: 500 + state.assets.size, name: filename, size: data.length, data, state: 'uploaded' })
  }
  const journal = []
  let elapsed = 0
  const options = {
    source: releaseSource, manifest, archive, directory, gh, npm, now,
    monotonicNow: () => elapsed,
    delay: async ms => { elapsed += ms; seen.push('wait') },
    record: evidence => journal.push(structuredClone(evidence)),
    verifySource: async () => { state.verified = true },
    verifyPublished: async (manifest, verifiedArchive) => {
      assert.equal(verifiedArchive, archive)
      assert.equal(JSON.parse(readFileSync(manifest)).channel, 'npm+github-release')
      assert.equal(JSON.parse(readFileSync(manifest)).archive.assetId, state.assets.get(archivename).id)
    },
  }
  return { state, seen, journal, install, draft, asset, options }
}

for (const [version, previous] of [['0.1.4', '0.0.0-stage'], ['0.2.0', '0.1.4']]) {
  test(`fresh OIDC publish, byte-for-byte mirror and promotion from ${previous} to ${version}`, async t => {
    const f = harness(t, version)
    const archivename = `idmlflow-sdk-${version}.tgz`, manifestname = `idmlflow-sdk-${version}.json`
    f.state.latest = previous
    const evidence = await sdk.reconcileRelease(f.options)
    assert.deepEqual(f.seen, ['npm-public', 'draft', 'upload:' + archivename, 'upload:' + manifestname,
      'upload:SHA256SUMS', 'mirror-public', 'latest'])
    const final = f.state.assets.get(manifestname).data
    assert.deepEqual(JSON.parse(final), { ...f.options.manifest, channel: 'npm+github-release',
      archive: { ...f.options.manifest.archive, assetId: 500 }, npm: { registry, name, version, integrity } })
    assert.equal(String(f.state.assets.get('SHA256SUMS').data), hash(final) + '  ' + manifestname + '\n' + hash(files) + '  ' + archivename + '\n')
    assert.equal(evidence.npm.public, true)
    assert.equal(evidence.npm.provenance.status, 'verified')
    assert.equal(evidence.tags.latest, version)
    assert.equal(evidence.tags.staging, version)
    assert.equal(evidence.github.draft, false)
  })
}

test('acknowledgment loss and delayed version visibility never cause a second publish', async t => {
  const f = harness(t)
  f.state.ackLost = true
  const original = f.options.npm.publish
  f.options.npm.publish = async (...args) => {
    try { await original(...args) }
    finally { f.state.hidden = 2 }
  }
  await sdk.reconcileRelease(f.options)
  assert.equal(f.seen.filter(operation => operation === 'npm-public').length, 1)
  assert.equal(f.seen.filter(operation => operation === 'wait').length, 2)
})

function delayedVersion(t, visibleAfter) {
  const f = harness(t, '0.3.0')
  f.state.latest = '0.2.0'
  let elapsed = 0, publishedAt
  const reads = []
  const { publish, version } = f.options.npm
  f.options.delay = async ms => { elapsed += ms }
  f.options.now = () => now() + elapsed
  f.options.monotonicNow = () => elapsed
  f.options.npm.publish = async path => {
    publishedAt = elapsed
    await publish(path)
  }
  f.options.npm.version = async requested => {
    if (publishedAt !== undefined) {
      reads.push(elapsed - publishedAt)
      if (elapsed - publishedAt < visibleAfter) {
        assert.deepEqual(f.seen, ['npm-public'], 'Mirror and promotion must wait for exact public version')
        return null
      }
    }
    return version(requested)
  }
  return { ...f, reads, elapsed: () => elapsed }
}

for (const ackLost of [false, true]) {
  test(`waits for 101-second npm visibility with ${ackLost ? 'lost' : 'received'} acknowledgment`, async t => {
    const f = delayedVersion(t, 101_000)
    f.state.ackLost = ackLost
    const evidence = await sdk.reconcileRelease(f.options)
    assert.ok(f.reads.at(-1) >= 101_000 && f.reads.at(-1) <= 120_000)
    assert.equal(f.seen.filter(operation => operation === 'npm-public').length, 1)
    assert.equal(evidence.tags.latest, '0.3.0')
  })
}

test('stops exact-version polling after 120 seconds and recovers the same release run', async t => {
  const f = delayedVersion(t, Infinity)
  f.state.ackLost = true
  await assert.rejects(sdk.reconcileRelease(f.options), /Acknowledgment lost/)
  assert.equal(f.elapsed(), 120_000)
  assert.ok(f.reads.at(-1) < 120_000)
  assert.deepEqual(f.seen, ['npm-public'])
  assert.equal(f.state.latest, '0.2.0')
  f.options.npm.version = async () => f.state.version
  f.options.source = { ...f.options.source, attempt: 2 }
  const evidence = await sdk.reconcileRelease(f.options)
  assert.equal(f.seen.filter(operation => operation === 'npm-public').length, 1)
  assert.equal(evidence.npm.provenance.attempt, 1)
  assert.equal(evidence.tags.latest, '0.3.0')
})

test('slow exact-version reads use the remaining deadline and never cause a second npm write', async t => {
  const f = delayedVersion(t, Infinity)
  const read = f.options.npm.version
  const budgets = []
  f.options.npm.version = async (version, timeoutMs) => {
    const result = await read(version)
    if (f.seen.includes('npm-public')) {
      budgets.push(timeoutMs)
      await f.options.delay(timeoutMs === undefined ? 19_000 : Math.min(timeoutMs, 19_000))
    }
    return result
  }
  await assert.rejects(sdk.reconcileRelease(f.options), /completion of npm-publish-requested/)
  assert.equal(f.elapsed(), 120_000)
  assert.equal(budgets.at(-1), 120_000 - f.reads.at(-1))
  assert.ok(budgets.at(-1) < 19_000)
  assert.deepEqual(f.seen, ['npm-public'])
  assert.equal(f.state.latest, '0.2.0')
})

test('a backwards wall clock cannot extend exact-version polling', async t => {
  const f = delayedVersion(t, Infinity)
  f.state.ackLost = true
  f.options.now = () => now() + f.elapsed() - (f.elapsed() >= 30_000 ? 60_000 : 0)
  const read = f.options.npm.version
  f.options.npm.version = async (version, timeoutMs) => {
    const result = await read(version)
    if (timeoutMs !== undefined) await f.options.delay(Math.min(timeoutMs, 19_000))
    return result
  }
  await assert.rejects(sdk.reconcileRelease(f.options), /Acknowledgment lost/)
  assert.equal(f.elapsed(), 120_000)
  assert.ok(f.reads.at(-1) < 120_000)
  assert.deepEqual(f.seen, ['npm-public'])
  assert.equal(f.state.latest, '0.2.0')
  assert.equal(f.journal[0].observedAt, new Date(now()).toISOString())
})

test('an exact version that settles at the elapsed deadline stays unobserved in this attempt', async t => {
  const f = delayedVersion(t, 119_000)
  const read = f.options.npm.version
  f.options.npm.version = async version => {
    const result = await read(version)
    if (result) await f.options.delay(1_000)
    return result
  }
  await assert.rejects(sdk.reconcileRelease(f.options), /completion of npm-publish-requested/)
  assert.equal(f.elapsed(), 120_000)
  assert.deepEqual(f.seen, ['npm-public'])
  assert.equal(f.state.latest, '0.2.0')
})

test('passes a positive integer remaining budget after a fractional clock tick', async t => {
  const f = delayedVersion(t, 1_000)
  const read = f.options.npm.version
  const delay = f.options.delay
  f.options.delay = ms => delay(ms + 0.25)
  f.options.npm.version = async (version, timeoutMs) => {
    if (timeoutMs !== undefined) {
      assert.ok(Number.isSafeInteger(timeoutMs) && timeoutMs > 0)
      assert.ok(timeoutMs <= 120_000 - f.elapsed())
    }
    return read(version)
  }
  const evidence = await sdk.reconcileRelease(f.options)
  assert.equal(evidence.tags.latest, '0.3.0')
})

test('missing provenance after an OIDC write remains an incomplete public staging result', async t => {
  const f = harness(t)
  const original = f.options.npm.publish
  f.options.npm.publish = async (...args) => { await original(...args); f.state.attested = false }
  await assert.rejects(sdk.reconcileRelease(f.options), /provenance/)
  assert.equal(f.journal.at(-1).npm.public, true)
  assert.equal(f.journal.at(-1).tags.staging, version)
  assert.equal(f.seen.includes('draft'), false)
})

test('an explicitly selected existing owner bootstrap records observed provenance absence', async t => {
  const f = harness(t)
  f.install()
  f.state.latest = version
  await assert.rejects(sdk.reconcileRelease(f.options), /provenance/)
  const evidence = await sdk.reconcileRelease({ ...f.options, ownerBootstrapVersion: version })
  assert.equal(evidence.npm.provenance.status, 'absent')
  assert.equal(f.seen.includes('npm-public'), false)
  assert.equal(f.seen.includes('latest'), false)
})

for (const [label, change, regexp] of [
  ['npm auth failure', f => { f.options.npm.version = async () => { throw Error('npm auth 401') } }, /401/],
  ['npm network failure', f => { f.options.npm.version = async () => { throw Error('npm network failure') } }, /network/],
  ['different registry integrity', f => { f.install(); f.state.version.dist.integrity = 'sha512-wrong' }, /integrity/],
  ['different registry version identity', f => { f.install(); f.state.version.version = '1.0.0' }, /identity/],
  ['different registry tarball origin', f => { f.install(); f.state.version.dist.tarball = 'https://example.com/a.tgz' }, /origin/],
  ['different downloaded registry bytes', f => { f.install(); f.state.wrongBytes = true }, /bytes/],
  ['conflicting existing GitHub release', f => { f.draft(); f.state.release.prerelease = true }, /release/],
  ['conflicting existing GitHub archive', f => { f.draft(); f.asset(archivename, Buffer.alloc(files.length)) }, /asset/],
  ['conflicting existing GitHub manifest', f => { f.draft(); f.asset(archivename, files); f.asset(manifestname, Buffer.from('{}')) }, /asset/],
  ['unexpected existing GitHub asset', f => { f.draft(); f.asset('other', Buffer.from('other')) }, /asset/],
]) test(label + ' fails before any mutation', async t => {
  const f = harness(t)
  change(f)
  await assert.rejects(sdk.reconcileRelease(f.options), regexp)
  assert.deepEqual(f.seen, [])
})

test('matches exact registry version and resumes a verified draft after upload interruption', async t => {
  const f = harness(t)
  f.state.brokenAsset = manifestname
  await assert.rejects(sdk.reconcileRelease(f.options), /Upload interrupted/)
  assert.equal(f.journal.at(-1).npm.public, true)
  assert.equal(f.journal.at(-1).github.draft, true)
  assert.equal(f.state.assets.size, 1)
  f.state.brokenAsset = null
  f.seen.length = 0
  await sdk.reconcileRelease(f.options)
  assert.deepEqual(f.seen, ['upload:' + manifestname, 'upload:SHA256SUMS', 'mirror-public', 'latest'])
  f.seen.length = 0
  await sdk.reconcileRelease(f.options)
  assert.deepEqual(f.seen, [])
})

test('retains the verified public version and mirror when latest advances before promotion', async t => {
  const f = harness(t)
  const publish = f.options.gh.publish
  f.options.gh.publish = async (...args) => { await publish(...args); f.state.latest = '0.10.0' }
  await assert.rejects(sdk.reconcileRelease(f.options), /newer latest/)
  assert.equal(f.state.latest, '0.10.0')
  assert.equal(f.journal.at(-1).github.draft, false)
  assert.equal(f.journal.at(-1).npm.public, true)
  assert.equal(f.journal.at(-1).tags.latest, '0.10.0')
  assert.equal(f.seen.includes('latest'), false)
})

test('checks checkout integrity again before the first mutation', async t => {
  const f = harness(t)
  f.options.verifySource = async () => { throw Error('remote tag moved before mutation') }
  await assert.rejects(sdk.reconcileRelease(f.options), /remote tag moved/)
  assert.deepEqual(f.seen, [])
})

test('anonymous registry reads distinguish explicit 404 from malformed, auth and network responses', async () => {
  const { createRegistry } = await import('../scripts/release-services.mjs')
  const status = (code, data) => async () => new Response(JSON.stringify(data), { status: code })
  assert.equal(await createRegistry(name, {}, status(404, { error: 'version not found' })).version(version), null)
  for (const code of [401, 403, 429, 500]) {
    await assert.rejects(createRegistry(name, {}, status(code, { error: 'unavailable' })).version(version), new RegExp(String(code)))
  }
  const network = async () => { throw Error('unexpected response') }
  await assert.rejects(createRegistry(name, {}, network).version(version), /network/)
  const redirect = async () => new Response(null, { status: 302, headers: { location: 'https://other.example' } })
  await assert.rejects(createRegistry(name, {}, redirect).version(version), /302/)
})

test('decodes npm SLSA bundle only for the expected package, workflow, Git object and original release run', async () => {
  const { readNpmStatement } = await import('../scripts/release-services.mjs')
  const predicateType = 'https://slsa.dev/provenance/v1'
  const oid = createHash('sha512').update(files).digest('hex')
  const ref = 'refs/tags/' + tag
  const github = 'https://github.com/' + repository
  const payload = {
    _type: 'https://in-toto.io/Statement/v1', predicateType,
    subject: [{ name: 'pkg:npm/%40spectral_labs/idmlflow@0.1.4', digest: { sha512: oid } }],
    predicate: {
      buildDefinition: {
        buildType: 'https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1',
        externalParameters: { workflow: { repository: github, ref, path: workflow } },
        resolvedDependencies: [{ uri: 'git+' + github + '@' + ref, digest: { gitCommit: commit } }],
      },
      runDetails: { builder: { id: 'https://github.com/actions/runner/github-hosted' },
        metadata: { invocationId: github + '/actions/runs/25/attempts/1' } },
    },
  }
  const encodeBundle = content => ({ dsseEnvelope: { payloadType: 'application/vnd.in-toto+json',
    payload: Buffer.from(JSON.stringify(content)).toString('base64') } })
  assert.deepEqual(readNpmStatement(encodeBundle(payload), name, source),
    { repository, tag, commit, runId: 25, attempt: 1, sha512: oid })
  for (const mutate of [
    p => { p.subject[0].name = 'pkg:npm/other@0.1.4' },
    p => { p.predicate.buildDefinition.resolvedDependencies[0].digest.gitCommit = 'b'.repeat(64) },
    p => { p.predicate.buildDefinition.externalParameters.workflow.path = ciPath },
    p => { p.predicate.buildDefinition.externalParameters.workflow.ref = 'refs/heads/main' },
    p => { p.predicate.runDetails.metadata.invocationId = github + '/actions/runs/72/attempts/1' },
  ]) {
    const bad = structuredClone(payload)
    mutate(bad)
    assert.throws(() => readNpmStatement(encodeBundle(bad), name, source), /provenance/)
  }
})

test('an owner bootstrap override cannot initiate an npm write if the existing version is absent', async t => {
  const f = harness(t)
  await assert.rejects(sdk.reconcileRelease({ ...f.options, ownerBootstrapVersion: version }), /existing public/)
  assert.deepEqual(f.seen, ['wait', 'wait', 'wait', 'wait'])
})

test('waits for the public staging tag to become visible before mirroring a fresh npm publish', async t => {
  const f = harness(t)
  const tags = f.options.npm.tags
  let stale = 2
  f.options.npm.tags = async () => {
    const observed = await tags()
    if (f.state.version && stale > 0) { stale--; return { ...observed, staging: null } }
    return observed
  }
  await sdk.reconcileRelease(f.options)
  const draft = f.seen.indexOf('draft')
  assert.deepEqual(f.seen.slice(0, draft), ['npm-public', 'wait', 'wait'])
})

test('downloads bounded GitHub archive bytes with the media type each endpoint accepts', async t => {
  const { createGitHub } = await import('../scripts/release-services.mjs')
  const directory = mkdtempSync(join(tmpdir(), 'idmlflow-gh-test-'))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const ciZip = Buffer.from('504b0506000000000000000000000000000000000000', 'hex') // Empty ZIP.
  const releaseAsset = Buffer.from('1f8b080000000000000303000000000000000000', 'hex') // Empty gzip.
  const endpoints = {
    [`repos/${repository}/actions/artifacts/102/zip`]: ['application/vnd.github+json', ciZip.toString('base64')],
    [`repos/${repository}/releases/assets/205`]: ['application/octet-stream', releaseAsset.toString('base64')],
  }
  symlinkSync(process.execPath, join(directory, 'node'))
  writeFileSync(join(directory, 'gh'), `#!/usr/bin/env node
const args = process.argv.slice(2)
const endpoint = ${JSON.stringify(endpoints)}[args.at(-1)]
if (args[0] !== 'api' || !endpoint) {
  console.error('HTTP 404')
  process.exit(1)
}
const [mediaType, payload] = endpoint
const accept = args.filter((arg, index) => args[index - 1] === '-H' && arg.startsWith('Accept:'))
if (accept.length !== 1 || accept[0] !== 'Accept: ' + mediaType) {
  console.error('HTTP 415')
  process.exit(1)
}
process.stdout.write(Buffer.from(payload, 'base64'))
`, { mode: 0o700 })

  const gh = createGitHub(repository, { PATH: directory })
  // Each download is buffered up to the reported size plus one byte.
  assert.deepEqual(gh.downloadArtifact(102, ciZip.length - 1), ciZip)
  assert.throws(() => gh.downloadArtifact(102, ciZip.length - 2), /Download verified CI artifact failed \(ENOBUFS\)/)
  assert.deepEqual(gh.downloadAsset(205, releaseAsset.length - 1), releaseAsset)
  assert.throws(() => gh.downloadAsset(205, releaseAsset.length - 2), /Download release asset failed \(ENOBUFS\)/)
})

test('only admits a bounded pair of exact CI artifact ZIP entries', async t => {
  const { unpackCandidate } = await import('../scripts/release-services.mjs')
  const out = mkdtempSync(join(tmpdir(), 'idmlflow-zip-test-'))
  t.after(() => rmSync(out, { recursive: true, force: true }))
  function fixture(entries) {
    return execFileSync('python3', ['-c', [
      'import io, json, sys, zipfile', 'output = io.BytesIO()',
      'with zipfile.ZipFile(output, "w") as archive:',
      '    for name, content in json.loads(sys.argv[1]): archive.writestr(name, content)',
      'sys.stdout.buffer.write(output.getvalue())',
    ].join('\n'), JSON.stringify(entries)])
  }
  const pair = [[archivename, 'archive'], [manifestname, 'manifest']]
  unpackCandidate(fixture(pair), out, manifestname, archivename, 8, 7)
  assert.equal(readFileSync(join(out, archivename), 'utf8'), 'archive')
  assert.equal(readFileSync(join(out, manifestname), 'utf8'), 'manifest')
  for (const bad of [[...pair, ['../outside', 'x']], [[archivename, 'archive'], [manifestname, 'oversized']]]) {
    const target = mkdtempSync(join(out, 'invalid-'))
    assert.throws(() => unpackCandidate(fixture(bad), target, manifestname, archivename, 8, 7), /Unpack the verified SDK pair/)
  }
})

test('refreshes exact version metadata while waiting for the registry provenance pointer', async t => {
  const f = harness(t)
  let reads = 0
  const versionMetadata = f.options.npm.version
  f.options.npm.version = async (...args) => {
    const result = await versionMetadata(...args)
    if (!result) return result
    const pointer = ++reads >= 3 ? { url: 'registered provenance' } : undefined
    return { ...result, dist: { ...result.dist, attestations: pointer } }
  }
  const provenance = f.options.npm.provenance
  f.options.npm.provenance = async metadata => metadata.dist.attestations ? provenance() : null
  const evidence = await sdk.reconcileRelease(f.options)
  assert.equal(evidence.npm.provenance.status, 'verified')
  assert.equal(f.seen.filter(operation => operation === 'npm-public').length, 1)
})

test('an existing dist-tag with temporarily missing version metadata cannot start an npm publish', async t => {
  const f = harness(t)
  f.install()
  f.state.attested = true
  f.state.staging = version
  f.state.hidden = 2
  await sdk.reconcileRelease(f.options)
  assert.equal(f.seen.includes('npm-public'), false)
})

test('uses separate empty npm config source files for both registry mutations', async t => {
  const { createRegistry } = await import('../scripts/release-services.mjs')
  const { options } = harness(t)
  const { directory } = options
  const userConfig = join(directory, 'user.npmrc')
  const globalConfig = join(directory, 'global.npmrc')
  writeFileSync(userConfig, '')
  writeFileSync(globalConfig, '')
  const cli = join(directory, 'npm-cli.mjs')
  writeFileSync(cli, 'console.log(JSON.stringify(process.argv.slice(2)))')
  const service = createRegistry(name, {
    IDMLFLOW_NPM_CLI: cli,
    IDMLFLOW_NPM_WORK: directory,
    ACTIONS_ID_TOKEN_REQUEST_URL: 'fake-oidc-url',
    ACTIONS_ID_TOKEN_REQUEST_TOKEN: 'fake-oidc-token',
  })
  const flags = ['--registry=https://registry.npmjs.org/', '--userconfig=' + userConfig,
    '--globalconfig=' + globalConfig, '--fetch-retries=0', '--fetch-timeout=30000', '--ignore-scripts']
  assert.deepEqual(JSON.parse(service.publish(options.archive)),
    ['publish', options.archive, '--access=public', '--tag=staging', '--provenance', ...flags])
  assert.deepEqual(JSON.parse(service.promote(version)), ['dist-tag', 'add', name + '@' + version, 'latest', ...flags])
})

test('malformed successful version metadata never authorizes npm or GitHub mutations', async t => {
  const { createRegistry } = await import('../scripts/release-services.mjs')
  for (const invalid of [null, [], 'unexpected text', 1]) {
    const f = harness(t)
    const service = createRegistry(name, {}, async () => Response.json(invalid))
    f.options.npm.version = service.version
    await assert.rejects(sdk.reconcileRelease(f.options), /Read exact npm version returned an invalid object/)
    assert.deepEqual(f.seen, [])
  }
})

test('a 502 starter placeholder reports the original draft and asset IDs without replacing anything', async t => {
  const f = harness(t)
  const upload = f.options.gh.upload
  f.options.gh.upload = async (id, path, assetName) => {
    if (assetName === manifestname) {
      f.state.assets.set(assetName, { id: 555, name: assetName, size: 0, state: 'starter' })
      throw Error('GitHub upload failed (HTTP 502)')
    }
    await upload(id, path, assetName)
  }
  const blocked = /GitHub draft 77 has an empty starter asset 555 \(idmlflow-sdk-0\.1\.4\.json\)/
  await assert.rejects(sdk.reconcileRelease(f.options), blocked)
  assert.deepEqual([...f.state.assets.keys()], [archivename, manifestname])
  assert.equal(f.journal.at(-1).phase, 'github-empty-starter')
  assert.deepEqual(f.journal.at(-1).github.blockedAsset, { id: 555, name: manifestname, bytes: 0, state: 'starter' })
  f.seen.length = 0
  await assert.rejects(sdk.reconcileRelease(f.options), blocked)
  assert.deepEqual(f.seen, [])
  assert.equal(f.state.release.draft, true)
  assert.equal(f.state.assets.get(manifestname).state, 'starter')

  // Simulate the maintainer clearing precisely the confirmed empty placeholder.
  f.state.assets.delete(manifestname)
  f.options.gh.upload = upload
  await sdk.reconcileRelease(f.options)
  assert.deepEqual(f.seen, [
    'upload:' + manifestname, 'upload:SHA256SUMS', 'mirror-public', 'latest',
  ])
})
