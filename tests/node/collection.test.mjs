import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Readable } from 'node:stream'
import { browserFacts } from './fixtures/browser-facts.mjs'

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
      assert.equal(facts.sha256, browserFacts[format].sha256)
      assert.equal(facts.members, browserFacts[format].members)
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

test('native image helper preserves TIFF identity and writes a verified PNG sidecar', async t => {
  const dir = await setup(t)
  await rm(join(dir, 'assembly/Second.idml'))
  const source = await readFile(join(root, 'tests/fixtures/images/rgb.tif'))
  await writeFile(join(dir, 'assembly/Links/plate.tif'), source)
  const { createHash } = await import('node:crypto')
  const hash = bytes => createHash('sha256').update(bytes).digest('hex')
  const reference = join(dir, 'house.odt')
  await writeFile(reference, execFileSync('python3', ['tests/fixtures/writers/reference.py', 'odt']))
  for (const format of ['markdown', 'docx', 'odt']) {
    const argv = [...args(dir, format), '--image-wasm', join(root, 'assets/images/magick.wasm')]
    if (format === 'odt') argv.push('--reference-doc', reference)
    const result = await run(dir, argv).done
    assert.equal(result.code, 0, result.stderr)
    const path = join(dir, 'out/Book')
    const receipt = JSON.parse(await readFile(join(path, 'receipt.json')))
    const plate = receipt.media.find(m => m.derivation)
    assert.equal(plate.derivation.sourceSha256, hash(source))
    assert.equal(plate.derivation.outputSha256, '875cdaa72b55b2b509fb287e0e4de3908b9694f7f6d45b1e79b82ae1e25a0c30')
    const artifact = join(path, 'document.' + (format === 'markdown' ? 'md' : format))
    const png = format === 'markdown' ? await readFile(join(path, plate.filename)) :
      execFileSync('python3', ['-c', 'from sys import argv; from zipfile import ZipFile; import sys; sys.stdout.buffer.write(ZipFile(argv[1]).read(argv[2]))',
        artifact, plate.location])
    assert.equal(plate.derivation.outputSha256, hash(png))
    assert.equal(plate.derivation.outputByteLength, png.length)
    assert.equal(png.subarray(0, 8).toString('hex'), '89504e470d0a1a0a')
    assert.equal(receipt.artifact.sha256, hash(await readFile(artifact)))
    await rm(join(dir, 'out'), { recursive: true })
  }
})

test('Node projection supplies each selected TIFF once and preserves original placements across writers', async t => {
  const { collectAssembly, createIdmlClient, projectDocument } = await import('@spectral_labs/idmlflow')
  const { createNodeIdmlWorkerFactory, createNodeImageConversionPort, createNodePandocAstPort } = await import('@spectral_labs/idmlflow/node')
  const { createHash } = await import('node:crypto')
  const hash = bytes => createHash('sha256').update(bytes).digest('hex')
  const dir = await setup(t)
  const book = execFileSync('python3', ['tests/fixtures/writers/book.py', 'tiff'])
  const plate = await readFile(join(root, 'tests/fixtures/images/rgb.tif'))
  const inputs = [{ relativePath: 'Book.idml', file: new Blob([book]) }, { relativePath: 'Links/plate.tif', file: new Blob([plate]) }]
  for (const side of ['east', 'west']) {
    const relativePath = 'Links/' + side + '/photo.png'
    inputs.push({ relativePath, file: new Blob([await readFile(join(dir, 'assembly', relativePath))]) })
  }
  const { engine, pandoc: budget } = JSON.parse(await readFile(join(dir, 'limits.json')))
  const mapping = JSON.parse(await readFile(join(dir, 'mapping.json')))
  const source = await collectAssembly(inputs, { limits: engine })
  const client = createIdmlClient({ limits: engine, workerFactory: createNodeIdmlWorkerFactory() })
  const writer = createNodePandocAstPort({ budget, timeoutMs: 30000, pandocWasmPath: wasm })
  let loads = 0, conversions = 0
  const codec = createNodeImageConversionPort({ loadWasm: async () => { loads++; return readFile(join(root, 'assets/images/magick.wasm')) } })
  const imageConversion = { convert(...args) { conversions++; return codec.convert(...args) }, dispose() { throw Error('caller-owned codec') } }
  t.after(async () => { await Promise.all([client.dispose(), writer.dispose(), codec.dispose()]); source.dispose() })
  const bookSource = source.documents[0], input = await bookSource.openInput()
  const doc = (await client.open(input).finally(input.release)).value
  const editorial = (await client.buildEditorial(doc, {})).value
  const mapped = (await client.applyMapping(editorial, mapping)).value
  const opts = { budget, imageConversion }
  const project = (target, host, extra) => projectDocument(client, mapped, target, writer, host, { ...opts, ...extra })
  await assert.rejects(project({ format: 'markdown', imageConversion: 'tiff-to-png-v1' }, bookSource.resourceHost,
    { imageConversion: undefined }), /requires an image conversion port/)
  await assert.rejects(project({ format: 'markdown' }, { async read(...args) {
    const supply = await bookSource.resourceHost.read(...args)
    if (supply.status === 'ok') supply.bytes[0] ^= 1
    return supply
  } }), /TIFF source differs/)
  assert.equal(conversions, 0)
  await assert.rejects(project({ format: 'markdown' }, bookSource.resourceHost, { imageConversion: {
    async convert(...args) {
      const result = await codec.convert(...args)
      result.bytes[0] ^= 1
      return result
    },
  } }), /output digest differs/)
  const reference = execFileSync('python3', ['tests/fixtures/writers/reference.py', 'odt'])
  let originalHash, expected, finalized
  const finalize = client.toPandoc
  client.toPandoc = async (...args) => { finalized = await finalize(...args); return finalized }
  for (const format of ['markdown', 'odt', 'docx']) {
    const before = conversions
    const out = await project({ format }, bookSource.resourceHost, format === 'odt' ? { referenceDoc: { filename: 'house.odt', bytes: reference } } : {})
    const images = out.receipt.media.filter(m => m.derivation)
    assert.equal(conversions - before, 3)
    assert.deepEqual(images.map(m => m.origin.kind), ['manifest', 'manifest', 'package', 'embedded'])
    assert.deepEqual(images[0].derivation, images[1].derivation)
    assert.equal(images[0].filename, images[1].filename)
    assert.match(images[0].path, /-1\.png$/)
    assert.equal(images[0].derivation.sourceSha256, hash(plate))
    assert.equal(out.receipt.artifact.sha256, hash(out.bytes))
    assert.equal(out.receipt.artifact.byteLength, out.bytes.length)
    assert.equal(out.receipt.math.length, 1)
    if (format === 'docx') assert.ok(out.receipt.options.docx.styles.length)
    if (format === 'markdown') {
      originalHash = out.receipt.sourceHash
      expected = images.map(m => hash(out.files[m.filename]))
      for (const [i, m] of images.entries()) assert.equal(m.derivation.outputSha256, expected[i])
      const { handleRequest } = await import('../../dist/node/collection.js')
      const encoded = b => Buffer.from(b).toString('base64')
      const data = { projection: finalized.value, versions: finalized.versions, generation: 1,
        diagnostics: [], reference: null, resources: {}, derivatives: {} }
      for (const media of out.receipt.media) {
        if (media.derivation) data.derivatives[media.derivation.index] = encoded(out.files[media.filename])
        else if (media.filename && media.origin.kind === 'manifest') data.resources[media.origin.id] = encoded(out.files[media.filename])
      }
      const config = { budget, timeoutMs: 30000, pandocWasmPath: wasm }
      const extraReceipt = structuredClone(data)
      extraReceipt.projection.resources.find(r => r.derivation).derivation.extra = 1
      const extraOrigin = structuredClone(data)
      extraOrigin.projection.resources.find(r => r.derivation).origin.extra = 1
      for (const altered of [
        extraReceipt, extraOrigin,
        { ...data, derivatives: { ...data.derivatives, 999: '' } },
        { ...data, derivatives: {} },
        { ...data, resources: { ...data.resources, [images[0].origin.id]: encoded(plate) } },
      ]) await assert.rejects(handleRequest({ kind: 'write', config, data: altered }, new AbortController().signal, 3),
        /Invalid native helper protocol/)
      const { png } = await import('./fixtures/png.mjs')
      assert.deepEqual(png(out.files[images[0].filename]).pixels,
        [255, 0, 10, 255, 0, 255, 20, 255, 0, 30, 255, 255, 101, 102, 103, 255, 37, 19, 93, 255, 219, 39, 25, 255])
      const embedded = png(out.files[images[3].filename])
      assert.deepEqual([embedded.w, embedded.h], [2, 3])
      assert.deepEqual(embedded.icc, await readFile(join(root, 'tests/fixtures/images/gray.icc')))
    } else {
      assert.equal(out.receipt.sourceHash, originalHash)
      assert.deepEqual(images.map(m => m.derivation.outputSha256), expected)
      assert.ok(images.every(m => m.disposition === 'embedded' && m.locations.length >= 1))
    }
  }
  assert.equal(loads, 1)
  assert.equal(source.ownedBytes, 0)
})

test('native CLI rejects altered image replies, derived provenance and mismatched Markdown sidecars', async t => {
  const dir = await setup(t)
  await rm(join(dir, 'assembly/Second.idml'))
  await cp(join(root, 'tests/fixtures/images/rgb.tif'), join(dir, 'assembly/Links/plate.tif'))
  const installed = await pack(dir, `
    import { readFileSync } from 'node:fs'
    const change = readFileSync('change', 'utf8')
    const write = process.stdout.write.bind(process.stdout)
    process.stdout.write = raw => {
      const msg = JSON.parse(raw)
      const value = msg.value
      if (value?.supplement && change === 'unknown') value.extra = 1
      const image = value?.receipt?.media.find(m => m.derivation)
      if (image && change === 'source') image.derivation.sourceSha256 = '0'.repeat(64)
      if (image && change === 'size') image.byteLength++
      if (image && change === 'office-primary') image.location = 'word/media/other.png'
      if (image && change === 'office-multiple') image.locations.push('word/media/other.png')
      if (image && change === 'office-duplicate') { image.locations.push(image.location); image.location = null }
      if (image && change === 'office-empty') { image.locations = ['']; image.location = '' }
      if (image && change === 'sidecar') value.files[image.filename] = 'AAAA'
      if (image && change === 'alias') {
        delete value.files[image.filename]
        image.filename = value.receipt.media.find(m => !m.derivation && m.filename).filename
        image.location = image.filename
        image.locations = [image.filename]
      }
      return write(JSON.stringify(msg))
    }
    await import(${JSON.stringify(realHelper)})
  `)
  for (const [change, error] of [['unknown', /unknown field|did not match any variant of untagged enum ImageReply/], ['source', /media provenance/],
    ['size', /media provenance/], ['sidecar', /linked file digest/], ['alias', /linked file|media provenance/i],
    ...['office-primary', 'office-multiple', 'office-duplicate', 'office-empty'].map(mode => [mode, /media provenance/])]) {
    await writeFile(join(dir, 'change'), change)
    const format = change.startsWith('office-') ? 'docx' : 'markdown'
    const result = await run(dir, [...args(dir, format), '--image-wasm', join(root, 'assets/images/magick.wasm')], installed).done
    assert.notEqual(result.code, 0, change)
    assert.match(result.stderr, error)
    assert.deepEqual(await readdir(join(dir, 'out')), [])
  }
})

test('image helper rejects extra fields on nested identities before opening the asset', async () => {
  const { handleRequest } = await import('../../dist/node/collection.js')
  const { runtimeProfiles } = await import('@spectral_labs/idmlflow')
  const { createHash } = await import('node:crypto')
  const source = await readFile(join(root, 'tests/fixtures/images/rgb.tif'))
  const config = { pandocWasmPath: wasm, budget: runtimeProfiles.cli.pandoc, timeoutMs: 30000 }
  const data = { id: { session: 1, slot: 0 }, generation: 1, modelHash: 'a'.repeat(64), profileHash: 'b'.repeat(64),
    imageWasmPath: join(root, 'absent-codec-for-protocol-test.wasm'),
    request: { index: 0, source: { part: 'Stories/Book.xml', nativeId: null, locator: { line: 1, column: 1, unit: 'unicodeScalar' } },
      origin: { kind: 'manifest', id: 'plate' }, sourceMediaType: 'image/tiff', sourceSha256: createHash('sha256').update(source).digest('hex'),
      sourceByteLength: source.length, width: 3, height: 2, orientation: 1, recipe: 'tiff-to-png-v1', sourceData: source.toString('base64') } }
  const run = data => handleRequest({ kind: 'image', config, data }, new AbortController().signal, 3)
  await assert.rejects(run(data), /ENOENT/)
  await assert.rejects(run({ ...data, imageWasmPath: join(root, 'tests/fixtures/images/rgb.tif') }),
    { diagnostic: { code: 'asset_integrity', phase: 'image.load', part: 'magick.wasm', severity: 'error',
        locator: null, message: 'magick.wasm differs from manifest' } })
  for (const key of ['id', 'source', 'locator', 'manifest', 'package', 'embedded']) {
    const malformed = structuredClone(data)
    if (key === 'id') malformed.id.extra = true
    else if (key === 'source') malformed.request.source.extra = true
    else if (key === 'locator') malformed.request.source.locator.extra = true
    else malformed.request.origin = { kind: key, id: key === 'embedded' ? 0 : 'plate', extra: true }
    await assert.rejects(run(malformed), /^Error: Invalid native helper protocol$/, key)
  }
})
