import { execFileSync } from 'node:child_process'
import { readVerifiedBindings } from './wasm-inputs.mjs'
import { buildImageWorkers } from './build-image-workers.mjs'
import { cpSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { resolve, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { build } from 'vite'

const root = new URL('../', import.meta.url)
const dist = resolve(process.argv[2] ?? fileURLToPath(new URL('dist', root)))
const manifest = JSON.parse(readFileSync(new URL('src/wasm/asset-manifest.json', root)))
readVerifiedBindings(fileURLToPath(root), fileURLToPath(new URL('wasm/', root)), manifest)
const require = createRequire(import.meta.url)
for (const project of ['tsconfig.build.json', 'tsconfig.node.json']) {
  execFileSync(process.execPath, [require.resolve('typescript/bin/tsc'), '--project', project, '--outDir', dist], {
    cwd: fileURLToPath(root), stdio: 'inherit',
  })
}

// Browser module Workers cannot inherit the page's import map. Emit a self-contained
// entry alongside the SDK from the same verified glue, with WASM acquired at runtime.
for (const [directory, source, filename] of [
  ['worker', 'idml.worker', 'idml.worker.js'],
  ['pandoc', 'worker', 'pandoc.worker.js'],
]) {
  await build({
    configFile: false,
    root: fileURLToPath(root),
    build: {
      target: 'es2022', emptyOutDir: false, outDir: join(dist, directory),
      license: { fileName: 'upstream/DEPENDENCIES.md' },
      lib: { entry: 'src/' + directory + '/' + source + '.ts', formats: ['es'], fileName: () => filename },
    },
  })
}
cpSync(new URL('src/pandoc/upstream/', root), join(dist, 'pandoc/upstream'), { recursive: true })
await buildImageWorkers(dist)
