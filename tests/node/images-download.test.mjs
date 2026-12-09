import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

const run = promisify(execFile)
const script = fileURLToPath(new URL('../../scripts/download-imagemagick.mjs', import.meta.url))
const provision = (...args) => run(process.execPath, [script, ...args])
const archive = process.env.IDMLFLOW_IMAGE_ARCHIVE

async function temporary(t) {
  const path = await mkdtemp(join(tmpdir(), 'idmlflow-test-images-'))
  t.after(() => rm(path, { recursive: true, force: true }))
  return path
}

test('extracts and atomically reuses the exact offline asset, including with concurrent provisioning', {
  skip: archive ? false : 'Set IDMLFLOW_IMAGE_ARCHIVE to the official npm archive',
}, async t => {
  const folder = await temporary(t)
  const target = join(folder, 'magick.wasm')
  await Promise.all([provision('--output', target, '--archive', archive), provision('--output', target, '--archive', archive)])
  const bytes = await readFile(target)
  assert.equal(bytes.length, 15_488_888)
  assert.equal(createHash('sha256').update(bytes).digest('hex'), '9d4d47d8cce4317c8dd2c05a57d896d71d99af454ac5d2ab51b43058cee417ae')
  await provision('--output', target, '--archive', join(folder, 'offline'))
  assert.deepEqual(await readdir(folder), ['magick.wasm'])
})

test('refuses altered archives and previously occupied targets without writing or redirection', async t => {
  const folder = await temporary(t)
  const target = join(folder, 'magick.wasm')
  const fake = join(folder, 'wrong.tgz')
  await writeFile(fake, Buffer.alloc(11_313_997))
  await assert.rejects(provision('--output', target, '--archive', fake), /SHA-256/i)
  assert.deepEqual(await readdir(folder), ['wrong.tgz'])
  await symlink(fake, target)
  await assert.rejects(provision('--output', target, '--archive', fake), /ELOOP/i)
  assert.equal((await readFile(fake)).length, 11_313_997)
})
