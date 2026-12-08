// The host provides the binary URL when it installs a text snapshot.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { cp, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { build, createLogger } from 'vite'

const root = fileURLToPath(new URL('../', import.meta.url))
const consumer = await mkdtemp(join(root, 'wasm/text-consumer-'))
try {
  const pkg = join(consumer, 'node_modules/@labs-spectral/idmlflow')
  await mkdir(join(pkg, 'wasm'), { recursive: true })
  await cp(join(root, 'dist'), join(pkg, 'dist'), { recursive: true })
  await cp(join(root, 'package.json'), join(pkg, 'package.json'))
  for (const file of ['idmlflow.js', 'idmlflow.d.ts', 'idmlflow_bg.wasm.d.ts']) {
    await cp(join(root, 'wasm', file), join(pkg, 'wasm', file))
  }
  await writeFile(join(consumer, 'package.json'), JSON.stringify({ name: 'text-snapshot-consumer', type: 'module' }))
  await writeFile(join(consumer, 'index.js'), "export { loadIdmlWasm, createIdmlClient, collectAssembly } from '@labs-spectral/idmlflow'\nexport { createPandocAstPort } from '@labs-spectral/idmlflow/pandoc'")
  await writeFile(join(consumer, 'use.ts'), `
    import { loadIdmlWasm, createIdmlClient, collectAssembly, type AssemblyFile } from '@labs-spectral/idmlflow'
    import type { Limits, ResourceManifest } from '@labs-spectral/idmlflow/contracts'
    import { installIdmlWorker, type TrustedModule } from '@labs-spectral/idmlflow/worker'
    import { createPandocAstPort, validatePandocAst, type BrowserPandocAstConfig, type PandocDocument } from '@labs-spectral/idmlflow/pandoc'
    export async function writeMarkdown(config: BrowserPandocAstConfig, ast: PandocDocument) {
      validatePandocAst(ast, config.budget)
      const port = createPandocAstPort(config)
      try { return await port.exportAst(ast, 'markdown', { budget: config.budget }) }
      finally { await port.dispose() }
    }
    export async function openAssembly(files: AssemblyFile[], limits: Limits, wasmAssetUrl: URL) {
      const source = await collectAssembly(files, { limits })
      const client = createIdmlClient({ limits, wasmAssetUrl, resourceHost: source.resourceHost })
      try {
        for (const doc of source.documents) await client.release((await client.open(await doc.openInput())).value)
      } finally { await client.dispose(); source.dispose() }
    }
    export async function asyncInspect(bytes: Uint8Array, manifest: ResourceManifest, limits: Limits, wasmAssetUrl: URL) {
      const client = createIdmlClient({ limits, wasmAssetUrl })
      try {
        const { value } = await client.open({ bytes, manifest, limits })
        const inspection = await client.inspect(value, {}, { signal: new AbortController().signal })
        await client.release(value)
        return inspection.value.sourceIds
      } finally { await client.dispose() }
    }
    export function install(modules: TrustedModule[]) { installIdmlWorker(self, { modules }) }
    export async function inspect(binary: Uint8Array, idml: Uint8Array, manifest: ResourceManifest, limits: Limits) {
      const engine = await loadIdmlWasm(binary)
      const opened = engine.open(idml, manifest, limits)
      if ('error' in opened) return opened.error.code
      return engine.inspect(opened.value, {})
    }`)
  const require = createRequire(import.meta.url)
  execFileSync(process.execPath, [require.resolve('typescript/bin/tsc'), '--noEmit', '--strict', '--skipLibCheck',
    '--target', 'ES2022', '--module', 'NodeNext', 'use.ts'], { cwd: consumer, stdio: 'inherit' })
  const failOnWarning = message => { throw new Error(message) }
  const bundle = await build({
    root: consumer, configFile: false, logLevel: 'silent',
    customLogger: { ...createLogger('silent'), warn: failOnWarning, warnOnce: failOnWarning },
    build: { lib: { entry: join(consumer, 'index.js'), formats: ['es'] }, target: 'esnext', write: false },
  })
  const outputs = [bundle].flat().flatMap(result => result.output)
  assert.ok(outputs.some(chunk => chunk.type === 'chunk' && chunk.exports.includes('loadIdmlWasm')))
  assert.ok(outputs.some(chunk => chunk.type === 'chunk' && chunk.exports.includes('createIdmlClient')))
  assert.ok(outputs.some(chunk => chunk.type === 'chunk' && chunk.exports.includes('collectAssembly')))
  assert.ok(outputs.some(item => item.fileName.endsWith('.js') && item.fileName.includes('idml.worker')))
  assert.ok(outputs.some(chunk => chunk.type === 'chunk' && chunk.exports.includes('createPandocAstPort')))
  assert.ok(outputs.some(item => item.fileName.endsWith('.js') && item.fileName.includes('pandoc.worker')))
  assert.ok(!outputs.some(item => item.fileName.endsWith('.wasm')))
  console.log('TypeScript checked and Vite built the SDK and Worker from the text-only snapshot.')
} finally {
  await rm(consumer, { recursive: true, force: true })
}
