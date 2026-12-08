import { build } from 'vite'
import { mkdir, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { execFileSync } from 'node:child_process'

const destination = process.argv[2]
const bundle = await build({
  configFile: false,
  logLevel: 'silent',
  build: { ssr: 'tests/fixtures/projection-book.ts', write: false },
})
const { bookFiles, limits, mapping } = await import(
  'data:text/javascript;base64,' + Buffer.from(bundle.output[0].code).toString('base64')
)
const files = bookFiles()
files.push({ ...files[0], name: 'Second.idml' })
for (const { name, bytes } of files) {
  const path = join(destination, 'assembly', name)
  await mkdir(dirname(path), { recursive: true })
  await writeFile(path, Buffer.from(bytes))
}
await writeFile(
  join(destination, 'limits.json'),
  JSON.stringify({
    schemaVersion: 1,
    engine: limits,
    pandoc: {
      maxInputBytes: 16000000,
      maxOutputBytes: 12000000,
      maxNodes: 100000,
      maxDepth: 100,
      maxFiles: 8,
      maxRssBytes: 1073741824,
    },
    timeoutMs: 30000,
  }),
)
await writeFile(join(destination, 'mapping.json'), JSON.stringify(mapping))
execFileSync('python3', [
  '-c',
  `from zipfile import ZipFile,ZIP_DEFLATED
from pathlib import Path
import sys
root=Path(sys.argv[1])
with ZipFile(root/'Collection.zip','w',ZIP_DEFLATED) as archive:
 for f in sorted((root/'assembly').rglob('*')):
  if f.is_file(): archive.write(f,f.relative_to(root/'assembly'))
`,
  destination,
])
