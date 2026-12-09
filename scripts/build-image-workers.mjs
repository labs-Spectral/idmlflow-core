import { createHash } from 'node:crypto'
import { cpSync, readFileSync, rmSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { build } from 'vite'
import manifest from '../src/images/asset-manifest.json' with { type: 'json' }

const root = new URL('../', import.meta.url)
const upstream = new URL('src/images/upstream/', root)

function verify(path, pin) {
  const bytes = readFileSync(path)
  if (bytes.length !== pin.bytes || createHash('sha256').update(bytes).digest('hex') !== pin.sha256)
    throw new Error('ImageMagick build input differs from the pinned manifest: ' + pin.member)
}

export async function buildImageWorkers(dist) {
  verify(new URL(import.meta.resolve(manifest.package)), manifest.glue)
  verify(new URL('LICENSE', upstream), manifest.license)
  verify(new URL('NOTICE', upstream), manifest.notice)
  for (const [directory, entry] of [['images', 'worker'], ['node', 'images-worker']]) {
    await build({
      configFile: false,
      root: fileURLToPath(root),
      build: {
        target: 'es2022', emptyOutDir: false, outDir: join(dist, directory),
        lib: { entry: 'src/' + directory + '/' + entry + '.ts', formats: ['es'], fileName: () => 'images.worker.js' },
        rollupOptions: { external: directory === 'node' ? ['node:worker_threads'] : [] },
      },
    })
    for (const extension of ['.js', '.d.ts']) rmSync(join(dist, directory, entry + extension), { force: true })
  }
  // The published glue is contained in the Workers and never imported from a dev package.
  for (const extension of ['.js', '.d.ts']) rmSync(join(dist, 'images', 'runtime' + extension), { force: true })
  cpSync(new URL('src/images/asset-manifest.json', root), join(dist, 'images/asset-manifest.json'))
  cpSync(upstream, join(dist, 'images/upstream'), { recursive: true })
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url)
  await buildImageWorkers(resolve(process.argv[2] ?? fileURLToPath(new URL('dist', root))))
