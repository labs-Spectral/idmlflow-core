import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const registry = 'https://registry.npmjs.org/'
const predicateType = 'https://slsa.dev/provenance/v1'
const publishPath = '.github/workflows/publish.yml'
const jsonLimit = 8 * 1024 ** 2
const requestTimeout = 30_000

function require(condition, message) {
  if (!condition) throw Error(message)
}

// Keep CLI output and response bodies out of the journal and workflow logs.
function run(command, args, { action, env, cwd, input, limit = jsonLimit, timeout = 90_000 }) {
  try {
    return execFileSync(command, args, { env, cwd, input, maxBuffer: limit, timeout, stdio: ['pipe', 'pipe', 'pipe'] })
  } catch (error) {
    const stderr = String(error.stderr ?? '')
    const code = /\bHTTP [1-5][0-9]{2}\b/.exec(stderr)?.[0] ??
      /\bnpm error code (E[A-Z0-9_]+)\b/.exec(stderr)?.[1] ?? error.code ?? 'exit ' + error.status
    throw Error(action + ' failed (' + code + ')')
  }
}

function readJson(bytes, action) {
  try { return JSON.parse(bytes) }
  catch { throw Error(action + ' returned invalid JSON') }
}

async function request(url, { operation, maximum = jsonLimit, init = {}, notFound = false, fetcher = fetch, timeoutMs = requestTimeout }) {
  let response
  try {
    response = await fetcher(url, { redirect: 'error', signal: AbortSignal.timeout(Math.min(requestTimeout, timeoutMs)), ...init })
  } catch { throw Error(operation + ' network request failed') }
  if (response.status === 404 && notFound) {
    await response.body?.cancel()
    return null
  }
  if (!response.ok) {
    await response.body?.cancel()
    throw Error(operation + ' failed (HTTP ' + response.status + ')')
  }
  const declared = Number(response.headers.get('content-length'))
  if (declared > maximum) {
    await response.body?.cancel()
    throw Error(operation + ' response exceeds its size limit')
  }
  const chunks = []
  let total = 0
  try {
    for await (const chunk of response.body ?? []) {
      total += chunk.length
      if (total > maximum) throw Error(operation + ' response exceeds its size limit')
      chunks.push(chunk)
    }
  } catch (error) {
    if (total > maximum) throw error
    throw Error(operation + ' network read failed')
  }
  return Buffer.concat(chunks, total)
}

export function createGitHub(repository, env) {
  const base = 'repos/' + repository + '/'
  const api = (path, flags, action, limit) => run('gh',
    ['api', '--hostname', 'github.com', '-H', 'X-GitHub-Api-Version: 2022-11-28', ...flags, base + path],
    { action, env, limit })
  const single = (path, action) => readJson(api(path, [], action), action)
  const list = (path, action, field) => readJson(api(path, ['--paginate', '--slurp'], action), action)
    .flatMap(page => field ? page[field] : page)
  const binary = (path, action, size) => api(path, ['-H', 'Accept: application/octet-stream'], action, size + 1)
  return {
    branch: () => single('branches/main', 'Read protected branch'),
    workflow: () => single('actions/workflows/ci.yml', 'Identify CI workflow'),
    runs: commit => list('actions/workflows/ci.yml/runs?branch=main&head_sha=' + commit + '&per_page=100',
      'Find CI runs for tag commit', 'workflow_runs'),
    attempt: (runId, attempt) => single('actions/runs/' + runId + '/attempts/' + attempt, 'Read CI attempt'),
    jobs: (runId, attempt) => list('actions/runs/' + runId + '/attempts/' + attempt + '/jobs?per_page=100',
      'Read CI attempt jobs', 'jobs'),
    artifacts: runId => list('actions/runs/' + runId + '/artifacts?per_page=100', 'Find CI attempt artifacts', 'artifacts'),
    artifact: id => single('actions/artifacts/' + id, 'Read immutable CI artifact'),
    downloadArtifact: (id, size) => api('actions/artifacts/' + id + '/zip',
      ['-H', 'Accept: application/vnd.github+json'], 'Download verified CI artifact', size + 1),
    release: tag => {
      // Listing with contents:write also finds drafts. The public tag endpoint is insufficient for recovery.
      const matches = list('releases?per_page=100', 'Find GitHub release').filter(release => release.tag_name === tag)
      require(matches.length <= 1, 'Conflicting GitHub releases share the tag')
      if (!matches.length) return null
      const [release] = matches
      require(Number.isSafeInteger(release.id) && release.id > 0, 'Invalid GitHub release ID')
      return { ...release, assets: list('releases/' + release.id + '/assets?per_page=100', 'List GitHub release assets') }
    },
    downloadAsset: (id, size) => binary('releases/assets/' + id, 'Download release asset', size),
    createDraft: tag => run('gh', ['release', 'create', tag, '--repo', 'github.com/' + repository, '--verify-tag', '--draft',
      '--latest=false', '--title', 'IDMLFlow ' + tag.slice('idmlflow-v'.length),
      '--notes', 'Verified SDK archive, source manifest and SHA-256 checksums.'], { action: 'Create GitHub release draft', env }),
    upload: (id, file, name) => request('https://uploads.github.com/' + base + 'releases/' + id + '/assets?name=' + encodeURIComponent(name),
      { operation: 'Upload GitHub release asset', init: { method: 'POST', headers: {
        authorization: 'Bearer ' + env.GH_TOKEN, 'content-type': 'application/octet-stream',
        accept: 'application/vnd.github+json', 'x-github-api-version': '2022-11-28',
      }, body: readFileSync(file) } }),
    publish: id => api('releases/' + id, ['--method', 'PATCH', '-F', 'draft=false', '-f', 'make_latest=false'], 'Publish GitHub release'),
  }
}

export function unpackCandidate(zip, directory, metadata, archive, maxMetadata, maxArchive) {
  run('python3', ['-c', `
import io
from pathlib import Path
import shutil
import sys
import zipfile

out = Path(sys.argv[1])
limits = {sys.argv[2]: int(sys.argv[4]), sys.argv[3]: int(sys.argv[5])}
with zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read())) as pack:
    info = pack.infolist()
    if len(info) != len(limits) or {i.filename for i in info} != limits.keys():
        raise ValueError("unexpected SDK artifact entries")
    for entry in info:
        if not 0 < entry.file_size <= limits[entry.filename]:
            raise ValueError("unexpected SDK artifact entry length")
        with pack.open(entry) as source, (out / entry.filename).open("xb") as target:
            shutil.copyfileobj(source, target, 1024 * 1024)
`, directory, metadata, archive, String(maxMetadata), String(maxArchive)], { action: 'Unpack the verified SDK pair', input: zip })
}

export function readNpmStatement(bundle, name, source) {
  const github = 'https://github.com/' + source.repository
  const ref = 'refs/tags/' + source.tag
  const envelope = bundle?.dsseEnvelope
  require(envelope?.payloadType === 'application/vnd.in-toto+json' && typeof envelope.payload === 'string',
    'Invalid npm provenance envelope')
  const statement = readJson(Buffer.from(envelope.payload, 'base64'), 'npm provenance statement')
  const definition = statement?.predicate?.buildDefinition
  const workflow = definition?.externalParameters?.workflow
  const dependency = definition?.resolvedDependencies?.[0]
  const run = statement?.predicate?.runDetails
  const invocation = github + '/actions/runs/' + source.runId + '/attempts/'
  const value = run?.metadata?.invocationId
  const suffix = typeof value === 'string' && value.startsWith(invocation) && value.slice(invocation.length)
  const attempt = Number(suffix)
  const subject = statement?.subject?.[0]
  require(statement?._type === 'https://in-toto.io/Statement/v1' && statement.predicateType === predicateType &&
    statement.subject?.length === 1 && subject?.name === 'pkg:npm/' + name.replace(/^@/, '%40') + '@' + source.version &&
    typeof subject.digest?.sha512 === 'string' && /^[a-f0-9]{128}$/.test(subject.digest.sha512) &&
    definition?.buildType === 'https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1' &&
    workflow?.repository === github && workflow.ref === ref && workflow.path === publishPath &&
    definition.resolvedDependencies?.length === 1 && dependency?.uri === 'git+' + github + '@' + ref &&
    dependency.digest?.gitCommit === source.commit && run?.builder?.id === 'https://github.com/actions/runner/github-hosted' &&
    suffix && /^[1-9][0-9]*$/.test(suffix) && Number.isSafeInteger(attempt) && attempt <= source.attempt,
  'Registry provenance statement does not match this package, source and original run')
  return { repository: source.repository, tag: source.tag, commit: source.commit, runId: source.runId,
    attempt, sha512: subject.digest.sha512 }
}

function verifyNpmBundle(bundle, source, archive, env) {
  const directory = mkdtempSync(join(tmpdir(), 'idmlflow-provenance-'))
  try {
    const file = join(directory, 'bundle.json')
    writeFileSync(file, JSON.stringify(bundle), { mode: 0o600, flag: 'wx' })
    const ref = 'refs/tags/' + source.tag
    const identity = 'https://github.com/' + source.repository + '/' + publishPath + '@' + ref
    const options = ['attestation', 'verify', archive, '--bundle', file, '--digest-alg', 'sha512',
      '--repo', source.repository, '--cert-identity', identity, '--cert-oidc-issuer', 'https://token.actions.githubusercontent.com',
      '--source-ref', ref, '--source-digest', source.commit, '--deny-self-hosted-runners', '--format', 'json']
    const results = readJson(run('gh', options, { action: 'Verify npm provenance signature', env }), 'GitHub attestation verifier')
    require(results.length === 1, 'Expected one verified npm provenance certificate')
    const certificate = results[0]?.verificationResult?.signature?.certificate
    require(String(certificate?.sourceRepositoryIdentifier) === String(source.repositoryId),
      'npm provenance certificate repository ID differs')
  } finally { rmSync(directory, { recursive: true, force: true }) }
}

export function createRegistry(name, env, fetcher = fetch) {
  const npmRead = (url, operation, options = {}) => request(url, { operation, fetcher, ...options, init: {
    headers: { 'cache-control': 'no-cache' }, cache: 'no-store',
  } })
  const metadata = async (path, operation, notFound = false, timeoutMs) => {
    const data = await npmRead(registry + path, operation, { notFound, timeoutMs })
    if (data === null) return null
    const record = readJson(data, operation)
    require(record && typeof record === 'object' && !Array.isArray(record), operation + ' returned an invalid object')
    return record
  }
  const escaped = name.replace('/', '%2f')
  const isolatedNpm = (action, args) => {
    require(env.IDMLFLOW_NPM_CLI && env.IDMLFLOW_NPM_WORK && env.ACTIONS_ID_TOKEN_REQUEST_URL &&
      env.ACTIONS_ID_TOKEN_REQUEST_TOKEN, 'Missing isolated npm CLI or GitHub OIDC permissions')
    const cleanEnv = Object.fromEntries(Object.entries(env).filter(([key]) =>
      !/^(?:npm_config_|npm_token$|node_auth_token$|github_token$|gh_token$)/i.test(key)))
    return run(process.execPath, [env.IDMLFLOW_NPM_CLI, ...args, '--registry=' + registry,
      '--userconfig=' + join(env.IDMLFLOW_NPM_WORK, 'user.npmrc'),
      '--globalconfig=' + join(env.IDMLFLOW_NPM_WORK, 'global.npmrc'),
      '--fetch-retries=0', '--fetch-timeout=30000', '--ignore-scripts'],
    { action, env: cleanEnv, cwd: env.IDMLFLOW_NPM_WORK })
  }
  return {
    version: (version, timeoutMs) => metadata(escaped + '/' + version, 'Read exact npm version', true, timeoutMs),
    tags: () => metadata('-/package/' + escaped + '/dist-tags', 'Read public npm dist-tags'),
    download: (url, size) => npmRead(url, 'Download public registry tarball', { maximum: size }),
    provenance: async (version, source, archive) => {
      const attestation = version.dist.attestations
      if (attestation === undefined) return null
      const url = attestation?.url
      require(typeof url === 'string', 'Missing registry provenance URL')
      const actual = new URL(url)
      const path = decodeURIComponent(actual.pathname)
      require(actual.origin === new URL(registry).origin && !actual.username && !actual.password && !actual.search && !actual.hash &&
        path === '/-/npm/v1/attestations/' + name + '@' + source.version, 'Registry provenance endpoint differs')
      const payload = await npmRead(actual.href, 'Read npm provenance attestations', { notFound: true })
      if (payload === null) return null
      const { attestations } = readJson(payload, 'npm provenance endpoint')
      require(Array.isArray(attestations), 'Invalid npm provenance response')
      const matches = attestations.filter(entry => entry.predicateType === predicateType)
      if (!matches.length) return null
      require(matches.length === 1, 'Expected exactly one registry GitHub provenance attestation')
      const { bundle } = matches[0]
      const proof = readNpmStatement(bundle, name, source)
      verifyNpmBundle(bundle, source, archive, env)
      return proof
    },
    publish: archive => isolatedNpm('Publish SDK to public npm staging', ['publish', archive, '--access=public', '--tag=staging', '--provenance']),
    promote: version => isolatedNpm('Set npm latest', ['dist-tag', 'add', name + '@' + version, 'latest']),
  }
}
