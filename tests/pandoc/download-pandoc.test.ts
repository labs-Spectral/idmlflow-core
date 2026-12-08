import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, truncateSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from 'vitest'

test('rejects_wrong_pandoc_hash', () => {
  const dir = mkdtempSync(join(tmpdir(), 'idmlflow-pandoc-'))
  const cache = join(dir, 'pandoc.wasm')
  try {
    writeFileSync(cache, 'corrupt cache')
    truncateSync(cache, 58_379_729) // A wrong digest at the exact official size.
    const result = spawnSync(process.execPath, ['scripts/download-pandoc.mjs', '--output', cache], { encoding: 'utf8' })
    expect(result.status).toBe(1)
    expect(result.stderr).toMatch(/SHA-256/)
    expect(readFileSync(cache).subarray(0, 13).toString()).toBe('corrupt cache')
  } finally { rmSync(dir, { recursive: true, force: true }) }
})
