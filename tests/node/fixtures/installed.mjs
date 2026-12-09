// Copied into the isolated consumer alongside project-book.mjs. All SDK imports
// resolve from the installed archive. The script runs with the consumer as cwd.
import assert from 'node:assert/strict'
import { access, open, readFile, writeFile } from 'node:fs/promises'
import { projectBook } from './project-book.mjs'
import { createNodePandocAstPort } from '@spectral_labs/idmlflow/node'

const fixture = JSON.parse(await readFile('fixture.json'))
const filename = process.argv[2]
for (const dir of ['assets/pandoc', 'node_modules/@spectral_labs/idmlflow/assets/pandoc']) {
  await assert.rejects(access(dir), { code: 'ENOENT' })
}
await projectBook(fixture, filename, ['docx-reference'], async (out, key, input) => {
  await writeFile('actual.docx', out.bytes)
  await writeFile('actual-input.json', JSON.stringify(input))
})
const code = expected => error => error.diagnostic?.code === expected
await assert.rejects(projectBook(fixture, 'absent.wasm', ['docx-reference'], assert.fail), code('resource_missing'))
const fd = await open(filename, 'r+')
try { await fd.write(Uint8Array.of(255), 0, 1, 0) } finally { await fd.close() }
await assert.rejects(projectBook(fixture, filename, ['docx-reference'], assert.fail), code('asset_integrity'))
assert.throws(() => createNodePandocAstPort({ budget: fixture.budget, timeoutMs: 30000 }), code('invalid_contract'))
