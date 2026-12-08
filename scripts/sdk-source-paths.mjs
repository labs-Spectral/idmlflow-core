import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { lstatSync, readFileSync, realpathSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'

const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const git = (root, args, input) => execFileSync('git', args, { cwd: root, input, maxBuffer: 128 * 1024 ** 2 })

export function sourceInventory(root) {
  const revision = git(root, ['rev-parse', '--verify', 'HEAD']).toString().trim()
  assert.match(revision, /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/u, 'Expected a complete Git source revision')
  const tree = git(root, ['ls-tree', '-rz', '--full-tree', revision]).toString().split('\0').filter(Boolean)
  const files = tree.map(entry => {
    const match = /^(?:100644|100755) blob ([a-f0-9]+)\t([^\t\n\r]+)$/u.exec(entry)
    if (!match || match[1].length !== revision.length)
      throw Error('Expected regular source files with portable paths')
    return { id: match[1], path: match[2] }
  }).sort((a, b) => a.path < b.path ? -1 : a.path > b.path ? 1 : 0)
  const blobs = git(root, ['cat-file', '--batch'], files.map(file => file.id + '\n').join(''))
  let offset = 0
  const inputs = files.map(({ path, id }) => {
    const end = blobs.indexOf(10, offset)
    const [object, type, size] = blobs.toString('ascii', offset, end).split(' ')
    assert.ok(object === id && type === 'blob' && /^\d+$/.test(size), 'Invalid source object')
    offset = end + 1 + Number(size)
    assert.equal(blobs[offset++], 10)
    return { path, sha256: sha256(blobs.subarray(end + 1, offset - 1)) }
  })
  return { revision, sha256: sha256(JSON.stringify(inputs)), algorithm: 'SHA-256 of UTF-8 JSON array of path and SHA-256, sorted by path', inputs }
}

export function checkBuildSource(root, source) {
  assert.deepEqual(source, sourceInventory(root), 'Build source inventory differs from the checked-out revision')
}

// Preserve the leaf name: a symlink in place of the output is never a regular delivery file.
export function canonicalOutputPath(path) {
  return join(realpathSync.native(dirname(path)), basename(path))
}

export function checkWorkingInputs(root, source, outputFiles = []) {
  const status = git(root, ['status', '--porcelain=v1', '-z', '--untracked-files=all']).toString()
  const checkout = realpathSync.native(root)
  const outputs = new Set(outputFiles.filter(path => lstatSync(path, { throwIfNoEntry: false })?.isFile())
    .map(canonicalOutputPath))
  const dirty = status.split('\0').filter(Boolean).some(entry => {
    if (!entry.startsWith('?? ')) return true
    const path = join(checkout, entry.slice(3))
    return !lstatSync(path).isFile() || !outputs.has(canonicalOutputPath(path))
  })
  if (dirty)
    throw Error('Commit the build inputs before packaging')
  for (const row of source.inputs) {
    const path = join(checkout, row.path)
    assert.ok(lstatSync(path).isFile() && sha256(readFileSync(path)) === row.sha256, 'Changed source: ' + row.path)
  }
}
