import { copyFileSync, existsSync, linkSync, lstatSync, mkdirSync, mkdtempSync, realpathSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, isAbsolute, join, relative, sep } from 'node:path'

function checkExisting(target, source) {
  const stat = lstatSync(target, { throwIfNoEntry: false })
  if (!stat) return false
  if (!stat.isFile() || stat.size !== lstatSync(source).size || !readFileSync(target).equals(readFileSync(source)))
    throw Error('Output already contains a different candidate: ' + target)
  return true
}

function externalCandidate(root) {
  const checkout = realpathSync.native(root)
  for (const directory of [tmpdir(), '/tmp', dirname(checkout)]) {
    try {
      const base = realpathSync.native(directory)
      const path = relative(checkout, base)
      if (path === '..' || path.startsWith('..' + sep) || isAbsolute(path))
        return mkdtempSync(join(base, 'idmlflow-pack-'))
    } catch (error) {
      if (!['ENOENT', 'ENOTDIR', 'EROFS', 'EACCES', 'EPERM'].includes(error.code)) throw error
    }
  }
  throw Error('No writable temporary directory outside the source checkout')
}

// Some tool launchers create their own temporary files even for read-only Git operations.
export function withExternalTemp(root, operation) {
  const directory = externalCandidate(root)
  const previous = process.env.TMPDIR
  try {
    process.env.TMPDIR = directory
    return operation(directory)
  } finally {
    if (previous === undefined) delete process.env.TMPDIR
    else process.env.TMPDIR = previous
    rmSync(directory, { recursive: true, force: true })
  }
}

export function existingOutputPaths(directory, filenames) {
  if (!existsSync(directory)) return []
  const parent = realpathSync.native(directory)
  return filenames.map(name => join(parent, name))
}

export function createSdkOutput(root, output, filenames, buildAndVerify) {
  return withExternalTemp(root, candidate => {
    const receipt = buildAndVerify(candidate)
    mkdirSync(output, { recursive: true })
    const destination = realpathSync.native(output)
    // Stage on the destination filesystem so installation can use exclusive hard links.
    const staged = mkdtempSync(join(destination, '.install-'))
    try {
      for (const name of filenames) {
        const target = join(destination, name)
        const source = join(candidate, name)
        checkExisting(target, source)
        copyFileSync(source, join(staged, name))
      }
      for (const name of filenames) {
        const target = join(destination, name)
        try { linkSync(join(staged, name), target) }
        catch (error) {
          if (error.code !== 'EEXIST' || !checkExisting(target, join(staged, name))) throw error
        }
      }
    } finally { rmSync(staged, { recursive: true, force: true }) }
    return receipt
  })
}
