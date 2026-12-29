// Acquisition runs on the build host. Callers independently pin the external manifest SHA-256.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { constants, existsSync, realpathSync } from 'node:fs'
import { link, mkdir, mkdtemp, open, rm, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { tmpdir } from 'node:os'
import { fileURLToPath } from 'node:url'

// --preserve-symlinks-main can preserve the directory or the file alias in
// import.meta.url. Use the same module identity for dispatch and its companion.
const verifierPath = realpathSync(fileURLToPath(import.meta.url))

export function verifySdk(manifest, archive, ...options) {
  return JSON.parse(
    execFileSync(
      'python3',
      [join(dirname(verifierPath), 'sdk-archive.py'), 'verify', manifest, archive, ...options],
      { encoding: 'utf8', maxBuffer: 8 * 1024 ** 2 },
    ),
  )
}
const hash = (bytes) => createHash('sha256').update(bytes).digest('hex')

export async function acquireSdk({ version, manifestSha256, cacheDir, release, download }) {
  if (!['0.1.4', '0.2.0', '0.3.0', '0.4.0', '0.5.0', '0.6.0', '0.6.1', '0.6.2'].includes(version) || !/^[a-f0-9]{64}$/.test(manifestSha256))
    throw Error('Invalid delivery pin')
  const tag = 'idmlflow-v' + version
  const info = await release(tag)
  if (!info || info.tag_name !== tag || info.draft !== false || !Array.isArray(info.assets))
    throw Error('SDK release unavailable')
  function asset(name, maxSize) {
    const items = info.assets.filter((a) => a.name === name)
    const item = items[0]
    if (
      items.length !== 1 ||
      !Number.isSafeInteger(item.id) ||
      item.id <= 0 ||
      !Number.isSafeInteger(item.size) ||
      item.size < 1 ||
      item.size > maxSize ||
      item.state !== 'uploaded'
    )
      throw Error('Missing or invalid release asset: ' + name)
    return item
  }
  const base = 'idmlflow-sdk-' + version,
    metadata = asset(base + '.json', 4 * 1024 ** 2),
    pkg = asset(base + '.tgz', 64 * 1024 ** 2)
  await mkdir(cacheDir, { recursive: true })
  const stage = await mkdtemp(join(cacheDir, '.candidate-'))
  try {
    async function checked(item, digest) {
      const path = join(cacheDir, item.name)
      let handle, bytes
      try {
        handle = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
        const stat = await handle.stat()
        if (!stat.isFile() || stat.size !== item.size) throw Error('Cached archive or manifest size differs')
        bytes = await handle.readFile()
      } catch (e) {
        if (e.code !== 'ENOENT') throw e
      } finally {
        await handle?.close()
      }
      if (!bytes) bytes = await download(item.id, item.size)
      if (!(bytes instanceof Uint8Array) || bytes.length !== item.size || hash(bytes) !== digest)
        throw Error('Release archive or manifest digest differs')
      await writeFile(join(stage, item.name), bytes, { flag: 'wx' })
      return bytes
    }
    const record = JSON.parse(await checked(metadata, manifestSha256))
    if (
      record.engineVersion !== version ||
      record.archive?.assetId !== pkg.id ||
      record.archive?.bytes !== pkg.size ||
      record.archive.name !== pkg.name
    )
      throw Error('Release asset and manifest disagree')
    await checked(pkg, record.archive.sha256)
    verifySdk(join(stage, metadata.name), join(stage, pkg.name), '--published')
    for (const item of [pkg, metadata]) {
      try {
        await link(join(stage, item.name), join(cacheDir, item.name))
      } catch (e) {
        if (e.code !== 'EEXIST') throw e
      }
    }
    const manifest = join(cacheDir, metadata.name),
      archive = join(cacheDir, pkg.name)
    // Capture the final shared-cache pair once. The consumer gets separate files
    // constructed from the very bytes verified with its independent manifest pin.
    const owned = await mkdtemp(join(tmpdir(), 'idmlflow-sdk-consumer-'))
    try {
      const pair = join(owned, 'sdk')
      verifySdk(manifest, archive, '--published', '--manifest-sha256', manifestSha256, '--pair', pair)
      return { manifest: join(pair, metadata.name), archive: join(pair, pkg.name), directory: owned }
    } catch (error) {
      await rm(owned, { recursive: true, force: true })
      throw error
    }
  } finally {
    await rm(stage, { recursive: true, force: true })
  }
}
if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === verifierPath) {
  const args = process.argv.slice(2)
  if (args[0] === '--release') {
    if (args.length !== 5 || !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(args[1]))
      throw Error('Usage: --release OWNER/REPO VERSION MANIFEST_SHA256 CACHE_DIR')
    const [, repository, version, manifestSha256, cacheDir] = args
    const release = (tag) =>
      JSON.parse(execFileSync('gh', ['api', 'repos/' + repository + '/releases/tags/' + tag]))
    const download = (id, size) =>
      execFileSync(
        'gh',
        ['api', '-H', 'Accept: application/octet-stream', 'repos/' + repository + '/releases/assets/' + id],
        { maxBuffer: size + 1 },
      )
    console.log(JSON.stringify(await acquireSdk({ version, manifestSha256, cacheDir, release, download })))
  } else console.log(JSON.stringify(verifySdk(...args)))
}
