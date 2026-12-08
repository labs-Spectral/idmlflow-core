import { chromium } from 'playwright-core'
import { createServer } from 'node:http'
import { readFile } from 'node:fs/promises'
import { join, extname } from 'node:path'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'

export async function runInstalledBrowser(root) {
  const network = []
  const server = createServer(async (req, res) => {
    try {
      const path = new URL(req.url, 'http://localhost').pathname
      if (path.split('/').includes('..')) throw Error()
      const bytes = await readFile(join(root, 'dist', path === '/' ? 'index.html' : path))
      const mime = {
        '.html': 'text/html',
        '.js': 'application/javascript',
        '.wasm': 'application/wasm',
        '.json': 'application/json',
      }
      res.writeHead(200, {
        'content-type': mime[extname(path === '/' ? 'index.html' : path)] ?? 'application/octet-stream',
      })
      res.end(bytes)
      network.push({ path, sha256: createHash('sha256').update(bytes).digest('hex'), bytes: bytes.length })
    } catch {
      res.writeHead(404)
      res.end()
    }
  })
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve))
  let browser
  try {
    browser = await chromium.launch()
    const page = await browser.newPage(),
      workers = []
    page.on('worker', (w) => workers.push(new URL(w.url()).pathname))
    await page.goto('http://127.0.0.1:' + server.address().port)
    const output = await page.evaluate(() => window.proof)
    assert.ok(output.bytes > 1000 && output.media === 2)
    assert.equal(workers.length, 2)
    return {
      output,
      workers,
      browser: browser.version(),
      network: network.filter((r) => r.path.endsWith('.wasm')),
    }
  } finally {
    await browser?.close()
    await new Promise((r) => server.close(r))
  }
}
