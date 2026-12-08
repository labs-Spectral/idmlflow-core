import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Readable } from 'node:stream'

test('built helper rejects oversized and unknown protocol requests before dispatch', async () => {
  const module = await import('../../dist/node/collection.js').catch((e) =>
    e.code === 'ERR_MODULE_NOT_FOUND' ? {} : Promise.reject(e),
  )
  assert.equal(typeof module.readRequest, 'function', 'built native collection helper protocol')
  await assert.rejects(module.readRequest(Readable.from([Buffer.alloc(20, 32)]), 8), /limit|budget/i)
  await assert.rejects(module.readRequest(Readable.from([Buffer.from('{"version":9}')]), 1024), /version|protocol/i)
  await assert.rejects(
    module.readRequest(
      Readable.from([
        Buffer.from(
          JSON.stringify({
            version: 1,
            kind: 'math',
            data: {},
            config: {},
            executable: 'unrecognized',
          }),
        ),
      ]),
      1024,
    ),
    /protocol/i,
  )
  for (const kind of [['math'], ['write'], 42, null]) {
    await assert.rejects(
      module.readRequest(
        Readable.from([Buffer.from(JSON.stringify({ version: 1, kind, data: {}, config: {} }))]),
        1024,
      ),
      /protocol/i,
    )
  }
})

import { spawn, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { readFile, writeFile, mkdir, mkdtemp, readdir, rename, rm, cp, symlink, stat } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { setTimeout as delay } from 'node:timers/promises'

const root = fileURLToPath(new URL('../../', import.meta.url))
const cli = join(process.env.CARGO_TARGET_DIR || join(root, 'rust/target'), 'debug/idmlflow')
const realHelper = pathToFileURL(join(root, 'dist/node/pandoc-helper.js')).href
const wasm = join(root, 'assets/pandoc/pandoc.wasm')
async function setup(t) {
  const dir = await mkdtemp(join(tmpdir(), 'idmlflow collection '))
  t.after(() => rm(dir, { recursive: true, force: true }))
  execFileSync(process.execPath, ['tests/node/fixtures/cli-book.mjs', dir], { cwd: root })
  return dir
}
function args(dir, format = 'markdown') {
  return [
    'convert',
    '--input',
    join(dir, 'assembly'),
    '--output-dir',
    join(dir, 'out'),
    '--mapping',
    join(dir, 'mapping.json'),
    '--format',
    format,
    '--limits',
    join(dir, 'limits.json'),
    '--pandoc-wasm',
    wasm,
  ]
}
function run(dir, argv, packageRoot = root, launcher = false) {
  const launch = launcher
    ? [
        process.execPath,
        [join(root, 'scripts/cargo.mjs'), 'run', '-p', 'idmlflow-cli', '--bin', 'idmlflow', '--', ...argv],
      ]
    : [cli, argv]
  const child = spawn(launch[0], launch[1], {
    cwd: dir,
    env: { ...process.env, IDMLFLOW_NODE: process.execPath, IDMLFLOW_PACKAGE_ROOT: packageRoot },
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let stderr = ''
  child.stderr.on('data', (d) => {
    stderr += d
  })
  let stdout = ''
  child.stdout.on('data', (d) => {
    stdout += d
  })
  return { child, done: once(child, 'close').then(([code, signal]) => ({ code, signal, stderr, stdout })) }
}
async function until(check, reason) {
  const end = Date.now() + 15000
  while (Date.now() < end) {
    if (await check()) return
    await delay(5)
  }
  throw new Error(reason)
}
async function exists(path) {
  return stat(path).then(
    () => true,
    (e) => {
      if (e.code === 'ENOENT') return false
      throw e
    },
  )
}
async function pack(dir, source) {
  const path = join(dir, 'relocated package')
  await mkdir(join(path, 'dist/node'), { recursive: true })
  await writeFile(join(path, 'package.json'), '{"type":"module"}')
  await writeFile(join(path, 'dist/node/pandoc-helper.js'), source)
  return path
}

test('native binary formats preserve qualified book structures and an explicit ODT reference', async (t) => {
  const dir = await setup(t)
  await rm(join(dir, 'assembly/Second.idml'))
  const expected = JSON.parse(await readFile(new URL('./fixtures/browser-facts.json', import.meta.url)))
  const mappingPath = join(dir, 'mapping.json')
  const mapping = JSON.parse(await readFile(mappingPath, 'utf8'))
  // Generate a reference entirely from the installed WASM writer. Its default
  // paragraph and character styles may then be extended with the book's named styles.
  await writeFile(
    mappingPath,
    JSON.stringify({ ...mapping, roles: [], rules: mapping.rules.map(({ roles, ...rule }) => rule) }),
  )
  let r = await run(dir, args(dir, 'odt')).done
  assert.equal(r.code, 0, r.stderr)
  const ref = join(dir, 'Édition.odt')
  execFileSync('python3', [
    '-c',
    `from zipfile import ZipFile
import sys
with ZipFile(sys.argv[1]) as source, ZipFile(sys.argv[2],'w') as out:
 for entry in source.infolist():
  data=source.read(entry)
  if entry.filename=='styles.xml':
   data=data.replace(b'</office:styles>',b'<style:style style:name="IDML-P-epigraph" style:family="paragraph"/><style:style style:name="IDML-C-term" style:family="text"/></office:styles>')
  out.writestr(entry,data)
`,
    join(dir, 'out/Book/document.odt'),
    ref,
  ])
  await writeFile(mappingPath, JSON.stringify(mapping))
  await rm(join(dir, 'out'), { recursive: true })
  for (const format of ['docx', 'odt', 'epub']) {
    const target = join(dir, 'target.json')
    await writeFile(
      target,
      JSON.stringify({
        format,
        metadata: {
          title: { kind: 'MetaString', value: 'Meridian atlas qualification' },
          lang: { kind: 'MetaString', value: 'en' },
        },
      }),
    )
    const argv = [...args(dir, format), '--target', target]
    if (format === 'odt') argv.push('--reference-doc', ref)
    r = await run(dir, argv).done
    assert.equal(r.code, 0, r.stderr)
    const bytes = await readFile(join(dir, 'out/Book/document.' + format))
    const receipt = JSON.parse(await readFile(join(dir, 'out/Book/receipt.json')))
    assert.equal(receipt.math[0].tex, '\\frac{x}{2}')
    assert.equal(receipt.media.filter((m) => m.disposition === 'embedded').length, 2)
    if (format === 'odt') assert.equal(receipt.options.reference.originalPath, ref)
    else {
      const facts = JSON.parse(
        execFileSync('python3', [join(root, 'tests/node/fixtures/package-facts.py'), format], { input: bytes }),
      )
      assert.equal(facts.sha256, expected[format].sha256)
      assert.equal(facts.members, expected[format].members)
    }
    await rm(join(dir, 'out'), { recursive: true })
  }
})

test('process group joins on forced cancellation, cancellation during spawn and abnormal helper exit', async (t) => {
  const dir = await setup(t)
  await rm(join(dir, 'assembly/Second.idml'))
  const control = spawn(process.execPath, ['-e', 'setInterval(()=>{},1000)'])
  const controlClosed = once(control, 'close')
  t.after(async () => {
    control.kill()
    await controlClosed
  })
  const fake = await pack(
    dir,
    `
    import {spawn} from 'node:child_process'
    import {readFileSync,writeFileSync} from 'node:fs'
    const mode=readFileSync('mode','utf8')
    const start=()=>spawn(process.execPath,['-e',\`require('fs').writeFileSync('descendant',String(process.pid));setInterval(()=>require('fs').appendFileSync('heartbeat','.'),10)\`],{stdio:['ignore','ignore','ignore','ignore',Number(process.argv[4])],detached:false})
    process.on('SIGTERM',()=>{if(mode==='startup')start()})
    writeFileSync('leader',String(process.pid))
    if(mode!=='startup')start()
    if(mode==='abnormal'){
      const timer=setInterval(()=>{try{readFileSync('heartbeat');clearInterval(timer);process.exit(21)}catch{}},5)
    }
    setInterval(()=>{},1000)
  `,
  )
  for (const mode of ['forced', 'startup', 'abnormal']) {
    await writeFile(join(dir, 'mode'), mode)
    const { child, done } = run(dir, args(dir), fake)
    await until(() => exists(join(dir, mode === 'startup' ? 'leader' : 'heartbeat')), 'Missing owned process barrier')
    if (mode !== 'abnormal') child.kill('SIGINT')
    const r = await done
    assert.notEqual(r.code, 0)
    assert.ok(await exists(join(dir, 'descendant')), 'started a real descendant')
    const pulse = await readFile(join(dir, 'heartbeat'), 'utf8')
    await delay(100)
    assert.equal(await readFile(join(dir, 'heartbeat'), 'utf8'), pulse)
    const leader = Number(await readFile(join(dir, 'leader'), 'utf8'))
    assert.throws(() => process.kill(leader, 0), { code: 'ESRCH' }, 'direct child was reaped')
    assert.equal(control.exitCode, null)
    assert.equal(control.signalCode, null)
    assert.deepEqual(await readdir(join(dir, 'out')), [])
    for (const f of ['leader', 'descendant', 'heartbeat']) await rm(join(dir, f))
  }
})

test('real helper cooperative abort joins the Pandoc child before the CLI exits', async (t) => {
  const dir = await setup(t)
  const relocated = await pack(
    dir,
    `
    import {channel} from 'node:diagnostics_channel'
    import {writeFileSync} from 'node:fs'
    channel('child_process').subscribe(({process:child})=>{
      child.once('spawn',()=>{
        if(!child.spawnargs.some(a=>a.endsWith('/pandoc-child.js')))return
        writeFileSync('pandoc-started',String(child.pid))
        child.once('close',()=>writeFileSync('pandoc-closed','joined'))
      })
    })
    await import(${JSON.stringify(realHelper)})
  `,
  )
  const { child, done } = run(dir, args(dir), relocated)
  await until(() => exists(join(dir, 'pandoc-started')), 'No actual Pandoc child')
  child.kill('SIGINT')
  const r = await done
  assert.equal(r.code, 130, r.stderr)
  assert.equal(await readFile(join(dir, 'pandoc-closed'), 'utf8'), 'joined')
  assert.deepEqual(await readdir(join(dir, 'out')), [])
})

test('package launcher forwards Ctrl-C after one book and leaves no later output', async (t) => {
  const dir = await setup(t)
  const relative = args(dir).map((arg) => (arg.startsWith(dir + '/') ? arg.slice(dir.length + 1) : arg))
  const { child, done } = run(dir, relative, root, true)
  await until(() => exists(join(dir, 'out/Book/manifest.json')), 'First book did not publish')
  child.kill('SIGINT')
  const r = await done
  assert.notEqual(r.code, 0)
  assert.deepEqual(await readdir(join(dir, 'out')), ['Book'])
  assert.ok((await readFile(join(dir, 'out/Book/document.md'))).length)
  assert.ok((await readFile(join(dir, 'out/Book/receipt.json'))).length)
})

test('relocated compiled helper resolves from its selected package and validates explicit inputs', async (t) => {
  const dir = await setup(t)
  await rm(join(dir, 'assembly/Second.idml'))
  const installed = join(dir, 'installed sdk with spaces')
  await mkdir(installed)
  const missing = await run(dir, args(dir), installed).done
  assert.notEqual(missing.code, 0)
  assert.ok(missing.stderr.includes(join(installed, 'dist/node/pandoc-helper.js')))
  await cp(join(root, 'dist'), join(installed, 'dist'), { recursive: true })
  await cp(join(root, 'package.json'), join(installed, 'package.json'))
  await symlink(join(root, 'node_modules'), join(installed, 'node_modules'), 'dir')
  let r = await run(dir, args(dir), installed).done
  assert.equal(r.code, 0, r.stderr)
  assert.ok((await readFile(join(dir, 'out/Book/document.md'))).length)
  await rm(join(dir, 'out'), { recursive: true })
  const path = join(dir, 'limits.json')
  const original = JSON.parse(await readFile(path))
  for (const profile of [
    original.engine,
    { schemaVersion: 2, engine: original.engine },
    { schemaVersion: 1, engine: original.engine },
    { ...original, pandoc: null },
    { ...original, timeoutMs: 0 },
    { ...original, pandoc: { ...original.pandoc, maxRssBytes: 0 } },
  ]) {
    await writeFile(path, JSON.stringify(profile))
    r = await run(dir, args(dir), installed).done
    assert.notEqual(r.code, 0)
    assert.equal(await exists(join(dir, 'out/Book')), false)
  }
  await writeFile(path, JSON.stringify(original))
  await writeFile(join(dir, 'other.wasm'), 'not the pinned asset')
  const argv = args(dir)
  argv[argv.indexOf('--pandoc-wasm') + 1] = join(dir, 'other.wasm')
  r = await run(dir, argv, installed).done
  assert.notEqual(r.code, 0)
  assert.match(r.stderr, /Pandoc WASM size mismatch/)
  assert.equal(await exists(join(dir, 'out/Book')), false)
})

test('a final directory created during a real export survives the CLI commit', async (t) => {
  const dir = await setup(t)
  await rm(join(dir, 'assembly/Second.idml'))
  // Hold the packaged writer just after it has returned its complete payload.
  // The Rust supervisor cannot pass the commit gate while the helper is alive.
  const installed = await pack(
    dir,
    `
    import {existsSync,writeFileSync} from 'node:fs'
    import {setTimeout as delay} from 'node:timers/promises'
    const writing = existsSync('first-exchange-finished')
    await import(${JSON.stringify(realHelper)})
    if (writing) {
      writeFileSync('writer-finished','ready')
      while (!existsSync('release-writer')) await delay(5)
    } else writeFileSync('first-exchange-finished','ready')
  `,
  )
  const { done } = run(dir, args(dir), installed)
  await until(() => exists(join(dir, 'writer-finished')), 'Writer did not reach the publication barrier')
  const dest = join(dir, 'out/Book')
  assert.equal(await exists(dest), false)
  await mkdir(dest)
  const before = await stat(dest)
  await writeFile(join(dir, 'release-writer'), 'release')
  const result = await done
  assert.notEqual(result.code, 0)
  assert.match(result.stderr, /Book\.idml/)
  const after = await stat(dest)
  assert.deepEqual([before.dev, before.ino], [after.dev, after.ino])
  assert.deepEqual(await readdir(dest), [])
  assert.deepEqual(await readdir(join(dir, 'out')), ['Book'])
})

test('a collection keeps its selected directory and mapping across a parent move', async (t) => {
  const dir = await setup(t)
  const relocated = await pack(
    dir,
    `
    import {existsSync,writeFileSync} from 'node:fs'
    import {setTimeout as delay} from 'node:timers/promises'
    if(!existsSync('resume')){
      writeFileSync('ready','ready')
      while(!existsSync('resume'))await delay(5)
    }
    await import(${JSON.stringify(realHelper)})
  `,
  )
  const old = join(dir, 'out'),
    moved = join(dir, 'moved')
  const { done } = run(dir, args(dir), relocated)
  await until(() => exists(join(dir, 'ready')), 'missing preparation barrier')
  await rename(old, moved)
  await mkdir(old)
  await writeFile(join(dir, 'mapping.json'), '{}')
  await writeFile(join(dir, 'resume'), 'go')
  const result = await done
  assert.equal(result.code, 0, result.stderr)
  assert.deepEqual((await readdir(moved)).sort(), ['Book', 'Second'])
  assert.deepEqual(await readdir(old), [])
  const printed = result.stdout.trim().split('\n')
  for (const [i, book] of ['Book', 'Second'].entries()) {
    assert.equal((await stat(printed[i])).ino, (await stat(join(moved, book))).ino)
    const manifest = JSON.parse(await readFile(join(moved, book, 'manifest.json')))
    assert.equal(manifest.settings.mapping.name, 'Writers')
  }
})

test('native writer preserves embedded PNG bytes and enforces the input budget', async (t) => {
  const dir = await setup(t)
  await rm(join(dir, 'assembly/Second.idml'))
  const image = execFileSync(
    'python3',
    [
      '-c',
      `from pathlib import Path
from zipfile import ZipFile
from io import BytesIO
from base64 import b64encode
from zlib import crc32
import sys
root=Path('assembly')
p=root/'Book.idml'
png=(root/'Links/east/photo.png').read_bytes()
chunk=b'tEXt'+b'Description'+bytes([0])+b'X'*16384
png=png[:-12]+(len(chunk)-4).to_bytes(4,'big')+chunk+crc32(chunk).to_bytes(4,'big')+png[-12:]
with ZipFile(BytesIO(p.read_bytes())) as src, ZipFile(p,'w') as dest:
 for entry in src.infolist():
  data=src.read(entry)
  if entry.filename=='Stories/Book.xml':
   link=b'<Link LinkResourceURI="Links/east/photo.png"'
   assert data.count(link)==1
   data=data.replace(link,b'<Properties><Contents>'+b64encode(png)+b'</Contents></Properties><Link StoredState="Embedded" LinkResourceURI="embedded.png"')
  dest.writestr(entry,data)
sys.stdout.buffer.write(png)`,
    ],
    { cwd: dir },
  )
  const success = await run(dir, args(dir)).done
  assert.equal(success.code, 0, success.stderr)
  const receipt = JSON.parse(await readFile(join(dir, 'out/Book/receipt.json')))
  const media = receipt.media.find((item) => item.origin?.kind === 'embedded')
  assert.ok(media)
  assert.equal(media.disposition, 'linked')
  assert.deepEqual(await readFile(join(dir, 'out/Book', media.filename)), image)
  await rm(join(dir, 'out'), { recursive: true })
  const limits = JSON.parse(await readFile(join(dir, 'limits.json')))
  limits.pandoc.maxInputBytes = 8192
  await writeFile(join(dir, 'limits.json'), JSON.stringify(limits))
  const small = await run(dir, args(dir)).done
  assert.notEqual(small.code, 0)
  assert.match(small.stderr, /Native embedded media exceeds writer input budget/)
  assert.deepEqual(await readdir(join(dir, 'out')), [])
})
