import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { constants, existsSync, fstatSync, mkdirSync, mkdtempSync, openSync, closeSync, readSync, realpathSync,
  renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { setTimeout } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { checkDelivery } from './check-delivery.mjs'
import { createGitHub, createRegistry, unpackCandidate } from './release-services.mjs'
import { verifySdk } from './verify-sdk.mjs'

const repository = 'labs-Spectral/idmlflow-core'
const name = '@spectral_labs/idmlflow'
const registry = 'https://registry.npmjs.org/'
const ciPath = '.github/workflows/ci.yml'
const publishPath = '.github/workflows/publish.yml'
const tagPrefix = 'idmlflow-v'
const stable = /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/
const hex256 = /^[a-f0-9]{64}$/
const maxArchive = 64 * 1024 ** 2
const maxManifest = 4 * 1024 ** 2
const maxZip = maxArchive + maxManifest + 1024 ** 2
const journalName = 'release-journal.json'
const rootPath = fileURLToPath(new URL('..', import.meta.url))
const goodId = value => Number.isSafeInteger(value) && value > 0
const digest = (data, algorithm = 'sha256', encoding = 'hex') => createHash(algorithm).update(data).digest(encoding)
const sri = data => 'sha512-' + digest(data, 'sha512', 'base64')
const json = data => JSON.parse(data)
const encode = data => Buffer.from(JSON.stringify(data, null, 2) + '\n')
const tagRef = tag => 'refs/tags/' + tag

function require(condition, message) {
  if (!condition) throw Error(message)
}

export function tagVersion(tag) {
  const version = typeof tag === 'string' && tag.startsWith(tagPrefix) && tag.slice(tagPrefix.length)
  require(version && stable.test(version), 'Release requires an idmlflow-v tag with a stable version')
  return version
}

export function isCommit(commit) {
  return typeof commit === 'string' && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(commit) && !/^0+$/.test(commit)
}

function exactRepo(value, id) {
  return value?.id === id && value.full_name === repository && value.fork === false
}

export function validateSource({ repository: repo, repositoryId, tag, commit, runId, attempt,
  event, pkg, engine, head, remoteTag, remoteObject = remoteTag, ancestor, clean }) {
  require(repo === repository && goodId(repositoryId) && exactRepo(event.repository, repositoryId), 'Wrong release repository')
  const version = tagVersion(tag)
  require(pkg.name === name && pkg.private === true && pkg.version === version && engine === version,
    'Tag, SDK package and engine version must match')
  require(event.ref === tagRef(tag) && event.created === true && event.deleted === false && event.forced === false &&
    typeof event.before === 'string' && /^(?:0{40}|0{64})$/.test(event.before), 'Expected a new, unforced tag push')
  require(isCommit(commit) && isCommit(remoteObject) && commit === head && commit === remoteTag &&
    (event.after === commit || event.after === remoteObject), 'Checkout, push and remote tag commit differ')
  require(ancestor === true, 'Tagged commit is outside protected main history')
  require(clean === true, 'Release requires a clean source checkout')
  require(goodId(runId) && goodId(attempt), 'Invalid release workflow run identity')
  return { repository, repositoryId, tag, commit, version, runId, attempt }
}

function fullRun(run, source, workflowId) {
  return goodId(run.id) && goodId(run.run_attempt) && run.workflow_id === workflowId &&
    run.path === ciPath && run.head_sha === source.commit && run.head_branch === 'main' &&
    ['push', 'workflow_dispatch'].includes(run.event) && run.status === 'completed' && run.conclusion === 'success' &&
    exactRepo(run.repository, source.repositoryId) && exactRepo(run.head_repository, source.repositoryId)
}

function fullJobs(jobs, run) {
  return ['classify', 'core', 'sdk', 'Required checks'].every(name => {
    const matches = jobs.filter(job => job.name === name)
    return matches.length === 1 && matches.every(job => goodId(job.id) && job.run_id === run.id &&
      job.run_attempt === run.run_attempt && job.head_sha === run.head_sha &&
      job.status === 'completed' && job.conclusion === 'success')
  })
}

function validArtifact(asset, run, source, now) {
  const origin = asset.workflow_run
  return goodId(asset.id) && asset.name === 'verified-sdk-' + run.run_attempt && asset.expired === false &&
    Date.parse(asset.expires_at) > now() && goodId(asset.size_in_bytes) && asset.size_in_bytes <= maxZip &&
    typeof asset.digest === 'string' && asset.digest.startsWith('sha256:') && hex256.test(asset.digest.slice(7)) &&
    origin?.id === run.id && origin.repository_id === source.repositoryId &&
    origin.head_repository_id === source.repositoryId && origin.head_sha === source.commit && origin.head_branch === 'main'
}

export async function qualifiedArtifact(source, gh, now = Date.now) {
  const branch = await gh.branch()
  require(branch?.name === 'main' && branch.protected === true, 'The qualifying main branch must be protected')
  const workflow = await gh.workflow()
  require(goodId(workflow?.id) && workflow.path === ciPath, 'Invalid qualifying CI workflow')
  const runs = (await gh.runs(source.commit))
    .filter(run => fullRun(run, source, workflow.id)).sort((a, b) => b.id - a.id)
  for (const run of runs) {
    const attempt = await gh.attempt(run.id, run.run_attempt)
    if (!fullRun(attempt, source, workflow.id) || attempt.id !== run.id ||
      attempt.run_attempt !== run.run_attempt || attempt.event !== run.event) continue
    if (!fullJobs(await gh.jobs(run.id, run.run_attempt), run)) continue
    const matches = (await gh.artifacts(run.id)).filter(asset => asset.name === 'verified-sdk-' + run.run_attempt)
    if (matches.length !== 1 || !validArtifact(matches[0], run, source, now)) continue
    const [listed] = matches
    const asset = await gh.artifact(listed.id)
    require(validArtifact(asset, run, source, now) && asset.id === listed.id &&
      asset.digest === listed.digest && asset.size_in_bytes === listed.size_in_bytes,
    'Qualifying artifact identity differs from the run listing')
    const zip = await gh.downloadArtifact(asset.id, asset.size_in_bytes)
    const artifactSha256 = digest(zip)
    require(zip.length === asset.size_in_bytes && 'sha256:' + artifactSha256 === asset.digest, 'CI artifact ZIP checksum differs')
    return { zip, qualified: { workflowId: workflow.id, runId: run.id, attempt: run.run_attempt, assetId: asset.id,
      artifactSha256, event: run.event } }
  }
  throw Error('No qualifying full main CI attempt with a unique, unexpired artifact for this commit')
}

export function candidateIdentity(source, manifest, bytes) {
  require(manifest.schemaVersion === 2 && manifest.channel === 'unpublished' && manifest.npm === null &&
    manifest.sdkVersion === source.version && manifest.engineVersion === source.version &&
    manifest.source?.revision === source.commit, 'Candidate SDK version or source commit differs')
  const { archive } = manifest
  require(archive?.name === archiveName(source) && archive.assetId === null && archive.bytes === bytes.length &&
    bytes.length > 0 && bytes.length <= maxArchive && archive.sha256 === digest(bytes) && archive.integrity === sri(bytes),
  'Candidate archive bytes or integrity differ')
  return { name: archive.name, bytes: archive.bytes, sha256: archive.sha256, integrity: archive.integrity }
}

const archiveName = source => 'idmlflow-sdk-' + source.version + '.tgz'
const manifestName = source => 'idmlflow-sdk-' + source.version + '.json'

function canonicalTarball(url, version) {
  const expected = registry + '@spectral_labs/idmlflow/-/idmlflow-' + version + '.tgz'
  require(url === expected, 'Registry tarball origin or package path differs')
  return expected
}

function finalFiles(source, manifest, assetId, observed) {
  const record = { ...manifest, channel: 'npm+github-release', archive: { ...manifest.archive, assetId }, npm: observed }
  const manifestBytes = encode(record)
  return { manifestBytes, sums: Buffer.from(digest(manifestBytes) + '  ' + manifestName(source) + '\n' +
    manifest.archive.sha256 + '  ' + manifest.archive.name + '\n') }
}

function compareLatest(latest, version) {
  if (latest === null || latest === '0.0.0-stage') return -1
  require(typeof latest === 'string' && stable.test(latest), 'Unsupported current npm latest version')
  const a = latest.split('.').map(BigInt)
  const b = version.split('.').map(BigInt)
  for (const [index, part] of a.entries()) {
    if (part !== b[index]) return part > b[index] ? 1 : -1
  }
  return 0
}

const observedVersion = value => value === null ? null : typeof value === 'string' &&
  /^[0-9A-Za-z][0-9A-Za-z.+-]{0,127}$/.test(value) ? value : '[invalid]'

export async function reconcileRelease({ source, manifest, archive, directory, gh, npm, qualified, manifestSha256,
  ownerBootstrapVersion, now = Date.now, monotonicNow = () => performance.now(), delay = setTimeout, record,
  verifySource, verifyPublished }) {
  const archiveBytes = captured(archive, maxArchive)
  const archivePin = candidateIdentity(source, manifest, archiveBytes)
  const pin = manifestSha256 ?? digest(encode(manifest))
  const npmExpected = { registry, name, version: source.version, integrity: archivePin.integrity }
  const journal = { schemaVersion: 1, package: name, source, qualified, manifestSha256: pin, archive: archivePin,
    npm: null, tags: null, github: null, phase: 'preflight' }
  const save = (phase = journal.phase) => { journal.phase = phase; record({ ...journal, observedAt: new Date(now()).toISOString() }) }
  save()

  async function waitFor(read) {
    for (const interval of [0, 1000, 2000, 4000, 8000]) {
      if (interval) await delay(interval)
      const result = await read()
      if (result !== null) return result
    }
    return null
  }

  async function waitForExactVersion(read) {
    const start = monotonicNow()
    const deadline = 120_000
    let elapsed = 0
    for (const sample of [0, 1000, 3000, 7000, 15_000, 30_000, 45_000, 60_000, 75_000, 90_000, 105_000, 115_000, 119_000, deadline]) {
      if (sample < elapsed) continue
      if (sample > elapsed) await delay(sample - elapsed)
      const remaining = Math.floor(deadline - (monotonicNow() - start))
      if (remaining <= 0) break
      const observed = await read(remaining)
      elapsed = monotonicNow() - start
      if (elapsed >= deadline) break
      if (observed !== null) return observed
    }
    return null
  }

  let checkedBeforeMutation = false
  async function mutateOnce(phase, write, read, observe = waitFor) {
    if (!checkedBeforeMutation) {
      await verifySource()
      checkedBeforeMutation = true
    }
    save(phase)
    let failure
    try { await write() } catch (error) { failure = error }
    const observed = await observe(read)
    if (observed !== null) return observed
    throw failure ?? Error('Could not observe completion of ' + phase)
  }

  async function readTags() {
    const tags = await npm.tags()
    require(tags && typeof tags === 'object' && !Array.isArray(tags), 'Invalid npm dist-tag response')
    journal.tags = { latest: observedVersion(tags.latest ?? null), staging: observedVersion(tags.staging ?? null) }
    save()
    return journal.tags
  }

  async function readMirror(expectedId) {
    const release = await gh.release(source.tag)
    if (!release) return null
    require(goodId(release.id) && (expectedId === undefined || expectedId === release.id) && release.tag_name === source.tag &&
      release.prerelease === false && typeof release.draft === 'boolean' && Array.isArray(release.assets),
    'Conflicting GitHub release identity')
    const names = new Set([archivePin.name, manifestName(source), 'SHA256SUMS'])
    const assets = new Map()
    const ids = new Set()
    for (const asset of release.assets) {
      require(names.has(asset.name) && !assets.has(asset.name) && goodId(asset.id) && !ids.has(asset.id),
        'Conflicting GitHub release asset')
      if (release.draft && asset.state === 'starter' && asset.size === 0) {
        journal.github = { ...journal.github, releaseId: release.id, draft: true,
          blockedAsset: { name: asset.name, id: asset.id, bytes: 0, state: 'starter' } }
        save('github-empty-starter')
        throw Error(`GitHub draft ${release.id} has an empty starter asset ${asset.id} (${asset.name}). See README recovery.`)
      }
      require(asset.state === 'uploaded' && goodId(asset.size) && asset.size <= maxArchive,
        'Conflicting GitHub release asset')
      assets.set(asset.name, asset)
      ids.add(asset.id)
    }
    const tar = assets.get(archivePin.name)
    const expected = new Map([[archivePin.name, archiveBytes]])
    if (tar) {
      const { manifestBytes, sums } = finalFiles(source, manifest, tar.id, npmExpected)
      expected.set(manifestName(source), manifestBytes).set('SHA256SUMS', sums)
    }
    for (const [assetName, asset] of assets) {
      const data = expected.get(assetName)
      require(data && asset.size === data.length, 'Conflicting GitHub asset size or dependency: ' + assetName)
      const downloaded = await gh.downloadAsset(asset.id, asset.size)
      require(downloaded.length === asset.size && digest(downloaded) === digest(data), 'Conflicting GitHub asset bytes: ' + assetName)
    }
    require(release.draft || assets.size === names.size, 'Public GitHub release is missing a required asset')
    journal.github = { releaseId: release.id, draft: release.draft,
      assets: [...assets.values()].map(asset => ({ name: asset.name, id: asset.id, bytes: asset.size, sha256: digest(expected.get(asset.name)) })) }
    save()
    return { id: release.id, draft: release.draft, assets }
  }

  let mirror = await readMirror()
  function readVersion(timeoutMs) {
    return npm.version(source.version, timeoutMs)
  }
  function checkVersion(metadata) {
    require(metadata?.name === name && metadata.version === source.version &&
      metadata._id === name + '@' + source.version, 'Conflicting registry package identity')
    require(metadata.dist?.integrity === archivePin.integrity, 'Conflicting npm version integrity')
  }
  const ownerBootstrap = ownerBootstrapVersion === source.version
  let metadata = await readVersion()
  if (metadata === null) {
    // Trusted publishing needs an existing public package, even if this exact version returns 404.
    const { latest, staging } = await readTags()
    const expected = latest === source.version || staging === source.version || mirror
    if (ownerBootstrap || expected) {
      metadata = await (expected ? waitForExactVersion : waitFor)(readVersion)
      require(metadata !== null, 'Expected existing public npm version is not visible')
    }
  }
  const existing = metadata !== null
  if (!existing) metadata = await mutateOnce('npm-publish-requested', () => npm.publish(archive), readVersion, waitForExactVersion)
  checkVersion(metadata)
  const tarball = canonicalTarball(metadata.dist.tarball, source.version)
  const downloaded = await npm.download(tarball, archivePin.bytes)
  require(downloaded.length === archivePin.bytes && digest(downloaded) === archivePin.sha256 &&
    sri(downloaded) === archivePin.integrity, 'Registry tarball bytes differ from the CI archive')
  const receipt = { registry, name: metadata.name, version: metadata.version, integrity: metadata.dist.integrity }
  journal.npm = { ...receipt, public: true, tarball, observedExisting: existing, provenance: { status: 'pending' } }
  save('npm-version-verified')
  if (existing) {
    await readTags()
  } else {
    const staged = await waitFor(async () => {
      const tags = await readTags()
      return tags.staging === source.version || tags.latest === source.version ? tags : null
    })
    require(staged, 'The verified public version is not visible at staging or latest')
  }
  let current = metadata
  let advertisedProvenance = false
  const proof = await waitFor(async () => {
    if (!current) current = await readVersion()
    if (!current) return null
    checkVersion(current)
    advertisedProvenance ||= Boolean(current.dist.attestations?.provenance)
    const attested = await npm.provenance(current, source, archive)
    current = null
    return attested
  })
  if (proof === null) {
    journal.npm.provenance = { status: 'absent' }
    save()
    require(existing && ownerBootstrap && !advertisedProvenance && journal.tags.latest === source.version &&
      journal.tags.staging !== source.version, 'Expected verified GitHub provenance for this npm version')
    journal.npm.provenance.route = 'existing-owner-bootstrap'
  } else {
    require(proof.repository === repository && proof.tag === source.tag && proof.commit === source.commit &&
      proof.runId === source.runId && goodId(proof.attempt) && proof.attempt <= source.attempt &&
      proof.sha512 === digest(archiveBytes, 'sha512'), 'Registry provenance source or archive digest differs')
    journal.npm.provenance = { status: 'verified', workflow: publishPath, runId: proof.runId, attempt: proof.attempt,
      commit: proof.commit, sha512: proof.sha512 }
  }
  save('npm-provenance-checked')

  if (!mirror) mirror = await mutateOnce('github-draft-requested', () => gh.createDraft(source.tag), () => readMirror())
  const mirrorId = mirror.id
  async function ensureAsset(assetName, path) {
    if (!mirror.assets.has(assetName)) {
      require(mirror.draft, 'Release is already visible without all assets')
      mirror = await mutateOnce('github-upload-requested:' + assetName, () => gh.upload(mirrorId, path, assetName),
        async () => {
          const release = await readMirror(mirrorId)
          return release?.assets.has(assetName) ? release : null
        })
    }
  }
  await ensureAsset(archivePin.name, archive)
  const { manifestBytes, sums } = finalFiles(source, manifest, mirror.assets.get(archivePin.name).id, receipt)
  const final = join(directory, manifestName(source))
  const sumsPath = join(directory, 'SHA256SUMS')
  writeFileSync(final, manifestBytes)
  writeFileSync(sumsPath, sums)
  await verifyPublished(final, archive)
  journal.publishedManifestSha256 = digest(manifestBytes)
  save('github-mirror-prepared')
  await ensureAsset(manifestName(source), final)
  await ensureAsset('SHA256SUMS', sumsPath)
  mirror = await readMirror(mirrorId)
  require(mirror?.assets.size === 3, 'GitHub mirror disappeared before finalization')
  if (mirror.draft) {
    await mutateOnce('github-publish-requested', () => gh.publish(mirrorId), async () => {
      const release = await readMirror(mirrorId)
      return release?.draft === false ? release : null
    })
  }
  save('github-mirror-verified')
  const checkLatest = async () => {
    const tags = await readTags()
    if (compareLatest(tags.latest, source.version) > 0) {
      save('newer-latest-conflict')
      throw Error('Refusing to replace a newer latest npm version')
    }
    return tags.latest === source.version ? tags : null
  }
  if (!await checkLatest()) {
    await mutateOnce('npm-promote-requested', async () => {
      // Re-read after the last source check, immediately before npm's unconditional dist-tag PUT.
      if (!await checkLatest()) await npm.promote(source.version)
    }, checkLatest)
  }
  save('complete')
  return journal
}

function captured(file, maximum) {
  const fd = openSync(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
  try {
    const info = fstatSync(fd)
    require(info.isFile() && info.size > 0 && info.size <= maximum, 'Invalid release input size or file type')
    const data = Buffer.alloc(info.size + 1)
    let read = 0
    while (read < data.length) {
      const length = readSync(fd, data, read, data.length - read)
      if (!length) break
      read += length
    }
    require(read === info.size, 'Release input changed during read')
    return data.subarray(0, read)
  } finally { closeSync(fd) }
}

function externalOutput(root, directory) {
  let parent = directory
  while (!existsSync(parent)) parent = dirname(parent)
  const result = resolve(realpathSync(parent), relative(parent, directory))
  const outside = relative(realpathSync(root), result)
  require(outside === '..' || outside.startsWith('..' + sep) || isAbsolute(outside), 'Release output must be outside the source checkout')
  mkdirSync(result, { recursive: true, mode: 0o700 })
  return realpathSync(result)
}

function readSource(root, env) {
  const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'],
    timeout: 120_000, maxBuffer: 1024 ** 2 }).trim()
  const tag = env.GITHUB_REF_NAME
  const version = tagVersion(tag)
  const event = json(captured(env.GITHUB_EVENT_PATH, 4 * 1024 ** 2))
  require(env.GITHUB_EVENT_NAME === 'push' && env.GITHUB_REF === tagRef(tag) &&
    env.GITHUB_WORKFLOW_REF === repository + '/' + publishPath + '@' + tagRef(tag) &&
    env.GITHUB_SERVER_URL === 'https://github.com', 'Expected the tag publisher workflow on github.com')
  const origin = 'https://github.com/' + repository
  require([origin, origin + '.git'].includes(git('remote', 'get-url', 'origin')), 'Unexpected Git origin')
  const pkg = json(captured(join(root, 'package.json'), 1024 ** 2))
  const engines = ['core', 'wasm', 'cli'].map(crate => {
    const cargo = captured(join(root, 'rust', 'crates', crate, 'Cargo.toml'), 1024 ** 2).toString()
    return /^\[package\]\s*\n([^[]*)/m.exec(cargo)?.[1].match(/^version\s*=\s*"([^"]+)"\s*$/m)?.[1]
  })
  require(engines.every(engine => engine === version), 'Tag and Rust engine crate versions differ')
  const fetched = 'refs/idmlflow-release/tag'
  const ref = tagRef(tag)
  git('fetch', '--no-tags', 'origin', '+refs/heads/main:refs/remotes/origin/main', '+' + ref + ':' + fetched)
  const head = git('rev-parse', '--verify', 'HEAD^{commit}')
  let ancestor = true
  try { git('merge-base', '--is-ancestor', 'HEAD', 'refs/remotes/origin/main') }
  catch (error) {
    if (error.status !== 1) throw error
    ancestor = false
  }
  return validateSource({
    repository: env.GITHUB_REPOSITORY, repositoryId: Number(env.GITHUB_REPOSITORY_ID), tag,
    commit: env.GITHUB_SHA, runId: Number(env.GITHUB_RUN_ID), attempt: Number(env.GITHUB_RUN_ATTEMPT),
    event, pkg, engine: version, head, remoteTag: git('rev-parse', '--verify', fetched + '^{commit}'),
    remoteObject: git('rev-parse', '--verify', fetched), ancestor,
    clean: git('status', '--porcelain=v1', '--untracked-files=all') === '',
  })
}

function pair(source, directory) {
  return { archive: join(directory, archiveName(source)), metadata: join(directory, manifestName(source)) }
}

function checkCandidate(root, source, directory) {
  const { archive, metadata } = pair(source, directory)
  const manifestBytes = captured(metadata, maxManifest)
  const manifestSha256 = digest(manifestBytes)
  const manifest = json(manifestBytes)
  const archivePin = candidateIdentity(source, manifest, captured(archive, maxArchive))
  const checked = checkDelivery(root, metadata, archive, ['--manifest-sha256', manifestSha256])
  require(checked.revision === source.commit && checked.archive.sha256 === archivePin.sha256, 'Delivery source or archive differs')
  return { manifest, manifestSha256, archive, metadata, archivePin }
}

function acceptedQualification(qualified) {
  return qualified && goodId(qualified.workflowId) && goodId(qualified.runId) && goodId(qualified.attempt) &&
    goodId(qualified.assetId) && hex256.test(qualified.artifactSha256) && ['push', 'workflow_dispatch'].includes(qualified.event)
}

async function main([command, directory, ...rest], env) {
  require((command === 'candidate' || command === 'publish') && directory && !rest.length,
    'Usage: release-sdk.mjs candidate|publish OUTPUT_DIR')
  const root = realpathSync(rootPath)
  const output = externalOutput(root, resolve(directory))
  const source = readSource(root, env)
  const gh = createGitHub(repository, env)
  if (command === 'candidate') {
    const { zip, qualified } = await qualifiedArtifact(source, gh)
    unpackCandidate(zip, output, manifestName(source), archiveName(source), maxManifest, maxArchive)
    const { manifestSha256, archivePin } = checkCandidate(root, source, output)
    const data = encode({ schemaVersion: 1, package: name, source, qualified, manifestSha256, archive: archivePin })
    writeFileSync(join(output, 'candidate.json'), data, { flag: 'wx' })
    const pin = digest(data)
    if (env.GITHUB_OUTPUT) writeFileSync(env.GITHUB_OUTPUT, 'journal-sha256=' + pin + '\n', { flag: 'a' })
    console.log('Verified CI candidate journal SHA-256 ' + pin)
    return
  }

  const data = captured(join(output, 'candidate.json'), maxManifest)
  require(hex256.test(env.IDMLFLOW_CANDIDATE_SHA256) && digest(data) === env.IDMLFLOW_CANDIDATE_SHA256,
    'Read-only candidate job journal digest differs')
  const prior = json(data)
  const { attempt: candidateAttempt, ...candidateSource } = prior.source
  const { attempt, ...releaseSource } = source
  // A failed-jobs-only rerun may reuse the same run's successful acquisition job.
  require(goodId(candidateAttempt) && candidateAttempt <= attempt && encode(candidateSource).equals(encode(releaseSource)) &&
    prior.schemaVersion === 1 && prior.package === name && acceptedQualification(prior.qualified),
  'Read-only candidate journal source or qualified attempt differs')

  const incoming = pair(source, output)
  const snapshotParent = mkdtempSync(join(output, 'publish-'))
  const snapshot = join(snapshotParent, 'pair')
  verifySdk(incoming.metadata, incoming.archive, '--manifest-sha256', prior.manifestSha256, '--pair', snapshot)
  const verified = checkCandidate(root, source, snapshot)
  require(verified.manifestSha256 === prior.manifestSha256 && encode(verified.archivePin).equals(encode(prior.archive)),
    'Read-only candidate archive identity differs')
  const mirrorFiles = join(output, 'mirror')
  mkdirSync(mirrorFiles, { mode: 0o700, recursive: true })
  const record = value => {
    const staged = mkdtempSync(join(output, 'journal-'))
    try {
      const pending = join(staged, journalName)
      writeFileSync(pending, encode(value), { mode: 0o600, flag: 'wx' })
      renameSync(pending, join(output, journalName))
    } finally { rmSync(staged, { recursive: true, force: true }) }
  }
  await reconcileRelease({
    ...verified, source, qualified: prior.qualified, directory: mirrorFiles, gh, npm: createRegistry(name, env),
    ownerBootstrapVersion: env.IDMLFLOW_OWNER_BOOTSTRAP_VERSION, record,
    verifySource: () => {
      require(encode(readSource(root, env)).equals(encode(source)), 'Tag/source identity changed before mutation')
      require(checkCandidate(root, source, snapshot).manifestSha256 === prior.manifestSha256,
        'Candidate changed before mutation')
    },
    verifyPublished: (metadata, archive) => verifySdk(metadata, archive, '--published'),
  })
  console.log('Verified npm version and GitHub mirror. Read back npm latest.')
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { await main(process.argv.slice(2), process.env) }
  catch (error) {
    console.error('SDK release stopped: ' + error.message)
    process.exitCode = 1
  }
}
