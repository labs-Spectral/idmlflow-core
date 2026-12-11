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
        'content-security-policy': "default-src 'none'; connect-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'",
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
    const page = await browser.newPage(), workers = [], retired = [], external = []
    const closures = []
    const origin = 'http://127.0.0.1:' + server.address().port
    await page.route('**/*', route => {
      if (new URL(route.request().url()).origin === origin) return route.continue()
      external.push(route.request().url())
      return route.abort()
    })
    page.on('worker', worker => {
      const path = new URL(worker.url()).pathname
      workers.push(path)
      closures.push(new Promise(resolve => worker.once('close', () => {
        retired.push(path)
        resolve()
      })))
    })
    await page.goto(origin)
    const output = await page.evaluate(() => window.proof)
    assert.ok(output.bytes > 1000 && output.media === 2)
    assert.equal(workers.length, 2)
    assert.equal(output.imageLoads, 0)
    assert.ok(network.every(entry => !entry.path.includes('magick') && !entry.path.includes('images.worker')))
    const image = await page.evaluate(() => window.convertTiff())
    assert.equal(workers.length, 3)
    assert.match(workers[2], /images\.worker/)
    assert.equal(image.imageLoads, 1)
    assert.equal(image.ownedAfterDispose, 0)
    const chapter = await page.evaluate(() => window.projectChapter())
    assert.equal(workers.length, 5)
    let timer
    try {
      await Promise.race([
        Promise.all(closures),
        new Promise((_, reject) => { timer = setTimeout(() => reject(Error('Timed out waiting for Workers to close')), 10000) }),
      ])
    } finally { clearTimeout(timer) }
    assert.deepEqual([...retired].sort(), [...workers].sort())
    assert.deepEqual(external, [])
    return {
      output,
      chapter,
      image,
      workers,
      retired,
      browser: browser.version(),
      network: network.filter((r) => r.path.endsWith('.wasm')),
    }
  } finally {
    await browser?.close()
    await new Promise((r) => server.close(r))
  }
}
