import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../', import.meta.url))
const require = createRequire(import.meta.url)

test('built SDK declarations work in a strict ESM consumer', async (t) => {
  const consumer = mkdtempSync(join(tmpdir(), 'idmlflow-package-types-'))
  t.after(() => rmSync(consumer, { recursive: true, force: true }))
  const metadata = join(root, 'package.json')
  const pkg = JSON.parse(readFileSync(metadata, 'utf8'))
  const modules = join(consumer, 'node_modules')
  const installed = join(modules, pkg.name)

  mkdirSync(join(installed, 'wasm'), { recursive: true })
  copyFileSync(metadata, join(installed, 'package.json'))
  cpSync(join(root, 'dist'), join(installed, 'dist'), { recursive: true })
  for (const path of pkg.files.filter((path) => path.endsWith('.d.ts'))) {
    copyFileSync(join(root, path), join(installed, path))
  }
  for (const name of [...Object.keys(pkg.dependencies), '@types/node']) {
    const dest = join(modules, name)
    mkdirSync(dirname(dest), { recursive: true })
    symlinkSync(realpathSync(join(root, 'node_modules', name)), dest, 'junction')
  }
  writeFileSync(join(consumer, 'package.json'), JSON.stringify({ type: 'module' }))
  writeFileSync(join(consumer, 'index.ts'), `
import { createBrowserRuntime, projectDocument, checkComposition, composeDocument, type CompositionRequest, type ComposedArtifact, type ProjectedArtifact, type WordStyleName } from ${JSON.stringify(pkg.name)}
import { createNodeIdmlWorkerFactory } from ${JSON.stringify(pkg.name + '/node')}

declare const program: Parameters<typeof projectDocument>
declare const runtime: ReturnType<typeof createBrowserRuntime>
declare const selection: Parameters<typeof runtime.convert>
const names: readonly WordStyleName[] = [{family:'paragraph',roles:['quote'],name:'Quotation',referenceStyleId:'House'}]
projectDocument(program[0],program[1],{format:'docx'},program[3],program[4],{...program[5],wordStyleNames:names})
runtime.convert(selection[0],selection[1],{format:'docx'},{wordStyleNames:names})
declare const composition: CompositionRequest
declare const checked: Awaited<ReturnType<typeof checkComposition>>
if (checked.exportable) {
  const binding: string = checked.binding
  runtime.compose(composition, { expectedBinding: binding })
  composeDocument(program[0], composition, program[3], {budget:program[5].budget, expectedBinding:binding})
} else {
  const blocked: null = checked.binding
}
runtime.checkComposition(composition)
declare const composed: ComposedArtifact
const sha: string = composed.receipt.occurrences[0].source.sha256
// @ts-expect-error The versioned composition receipt is distinct from a single native projection.
const single: ProjectedArtifact = composed
declare const artifact: ProjectedArtifact
const writer = artifact.receipt.options.writer
const notes: string[] = writer.noteKinds
const namedCustomProperties: boolean = writer.metadata.namedCustomProperties
const wrap: string | undefined = 'wrap' in writer ? writer.wrap : undefined
// @ts-expect-error Named custom properties are recorded as a boolean.
const invalid: string = writer.metadata.namedCustomProperties

export { createNodeIdmlWorkerFactory, projectDocument, notes, namedCustomProperties, wrap }
`)

  for (const [resolution, module] of [['NodeNext', 'NodeNext'], ['Bundler', 'ESNext']]) {
    await t.test(resolution, () => {
      const result = spawnSync(process.execPath, [
        require.resolve('typescript/bin/tsc'), '--noEmit', '--strict', '--skipLibCheck', 'false',
        '--moduleResolution', resolution, '--module', module, '--target', 'ES2022',
        '--lib', 'ES2022,DOM,DOM.Iterable', '--types', 'node', '--resolveJsonModule', 'index.ts',
      ], { cwd: consumer, encoding: 'utf8' })
      assert.ifError(result.error)
      assert.equal(result.status, 0, result.stdout + result.stderr)
    })
  }
})
