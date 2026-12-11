import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
  chmodSync,
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  readlinkSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { join, resolve, dirname, relative } from 'node:path'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { verifySdk } from '../../scripts/verify-sdk.mjs'
import { runInstalledBrowser } from '../browser/installed-consumer.mjs'

const root = fileURLToPath(new URL('../../', import.meta.url))
const [manifest, archive, reportDir] = process.argv.slice(2).map((p) => resolve(p))
const delivery = JSON.parse(readFileSync(manifest)),
  pkg = JSON.parse(readFileSync(join(root, 'package.json')))
const profile = JSON.parse(readFileSync(join(root, 'src/runtime-calibration.json')))
const imageManifest = JSON.parse(readFileSync(join(root, 'src/images/asset-manifest.json')))
const asset = join(root, 'assets/pandoc/pandoc.wasm'),
  imageAsset = join(root, 'assets/images/magick.wasm'),
  sha = (bytes) => createHash('sha256').update(bytes).digest('hex')
const mapping = {
  name: 'Body',
  rules: [{ source: { category: 'paragraph', name: 'Body' }, target: { kind: 'Para' } }],
}
const temp = mkdtempSync(join(tmpdir(), 'idmlflow-clean-'))
mkdirSync(reportDir, { recursive: true })
function inventory(base) {
  const entries = []
  function walk(dir) {
    for (const name of readdirSync(dir).sort()) {
      const path = join(dir, name),
        s = lstatSync(path),
        key = relative(base, path)
      if (s.isDirectory()) walk(path)
      else entries.push([key, s.isSymbolicLink() ? 'link ' + readlinkSync(path) : sha(readFileSync(path))])
    }
  }
  walk(base)
  return sha(JSON.stringify(entries))
}
await test('clean_consumer_build_needs_no_rust', async () => {
  try {
    const masked = join(temp, 'masked')
    mkdirSync(masked)
    for (const name of ['cargo', 'rustc', 'wasm-bindgen', 'git', 'gh']) {
      writeFileSync(
        join(masked, name),
        '#!/bin/sh\necho "Unexpected build tool: ' + name + '" >&2\nexit 97\n',
      )
      chmodSync(join(masked, name), 0o755)
    }
    const bin = join(root, 'rust/target/debug/idmlflow')
    if (!existsSync(bin)) throw Error('Build the native CLI before qualifying its installed helper')
    for (const mode of ['full', 'snapshot']) {
      const cwd = join(temp, mode),
        versioned = 'assets/idmlflow/' + delivery.engineVersion
      mkdirSync(cwd)
      mkdirSync(join(cwd, 'public'), { recursive: true })
      const cache = join(cwd, 'store')
      const env = {
        PATH: masked + ':' + process.env.PATH,
        LANG: 'en_US.UTF-8',
        CI: '1',
        COREPACK_ENABLE_AUTO_PIN: '0',
        npm_config_registry: 'https://registry.npmjs.org',
        npm_config_userconfig: '/dev/null',
        XDG_CACHE_HOME: join(cwd, 'tool-cache'),
        PNPM_HOME: join(cwd, 'pnpm-home'),
      }
      const run = (exe, args, opts = {}) =>
        execFileSync(exe, args, { cwd, env, encoding: 'utf8', stdio: 'pipe', timeout: 180000, ...opts })
      const local = join(cwd, delivery.archive.name)
      copyFileSync(archive, local)
      verifySdk(manifest, local)
      if (mode === 'snapshot') {
        mkdirSync(join(cwd, 'vendor'))
        verifySdk(manifest, local, '--snapshot', join(cwd, 'vendor/idmlflow'))
      }
      const dependency = mode === 'full' ? 'file:' + delivery.archive.name : 'file:vendor/idmlflow'
      const consumer = {
        name: 'idmlflow-clean-consumer',
        private: true,
        type: 'module',
        packageManager: pkg.packageManager,
        dependencies: { [pkg.name]: dependency },
        devDependencies: {
          '@types/node': pkg.devDependencies['@types/node'],
          typescript: pkg.devDependencies.typescript,
          vite: pkg.devDependencies.vite,
        },
      }
      writeFileSync(join(cwd, 'package.json'), JSON.stringify(consumer))
      assert.ok(!existsSync(cache) && !existsSync(join(cwd, 'node_modules')))
      assert.equal(run('sh', ['-c', 'command -v cargo']).toString().trim(), join(masked, 'cargo'))
      run('pnpm', ['install', '--store-dir', cache, '--registry', 'https://registry.npmjs.org'])
      assert.doesNotMatch(readFileSync(join(cwd, 'pnpm-lock.yaml'), 'utf8'), /@imagemagick\/magick-wasm/)
      const installed = join(cwd, 'node_modules', pkg.name)
      if (mode === 'full') verifySdk(manifest, local, '--cache', realpathSync(installed))
      writeFileSync(join(cwd, 'installed.ts'), `
import { readFile } from 'node:fs/promises'
import { createBrowserRuntime, projectDocument, type WordStyleName } from '@spectral_labs/idmlflow'
export { createIdmlClient } from '@spectral_labs/idmlflow'
import { createNodeImageConversionPort } from '@spectral_labs/idmlflow/node'
import { createBrowserImageConversionPort, imageMagickAsset, type ImageConversionConfig, type ImageConversionPort } from '@spectral_labs/idmlflow/images'
import init, { RawEngine } from '@spectral_labs/idmlflow/wasm'
import { defaultIdmlWasmUrl } from '@spectral_labs/idmlflow/wasm-url'

declare const imageConfig: ImageConversionConfig
export const imagePorts: ImageConversionPort[] = [createBrowserImageConversionPort(imageConfig), createNodeImageConversionPort(imageConfig)]
export const imagePin: string = imageMagickAsset.wasm.sha256
declare const program: Parameters<typeof projectDocument>
declare const runtime: ReturnType<typeof createBrowserRuntime>
declare const selection: Parameters<typeof runtime.convert>
const names: readonly WordStyleName[] = [
  { family: 'paragraph', roles: ['epigraph'], name: 'House Quote', referenceStyleId: 'PressQuote' },
]
projectDocument(program[0], program[1], { format: 'docx' }, program[3], program[4], {
  ...program[5], wordStyleNames: names,
})
runtime.convert(selection[0], selection[1], { format: 'docx' }, { wordStyleNames: names })
projectDocument(program[0], program[1], { format: 'markdown' }, program[3], program[4], {
  ...program[5], markdownMediaDirectory: 'media',
})
runtime.convert(selection[0], selection[1], { format: 'markdown' }, { markdownMediaDirectory: 'media' })
// @ts-expect-error Only the fixed media directory is supported.
runtime.convert(selection[0], selection[1], { format: 'markdown' }, { markdownMediaDirectory: 'assets' })

export async function openRawEngine(): Promise<RawEngine> {
  const bytes = new Uint8Array(await readFile(defaultIdmlWasmUrl))
  await init({ module_or_path: bytes })
  return new RawEngine()
}
`)
      for (const [resolution, module] of [['NodeNext', 'NodeNext'], ['Bundler', 'ESNext']]) {
        run('pnpm', [
          'exec', 'tsc', '--noEmit', '--strict', '--skipLibCheck', 'false',
          '--moduleResolution', resolution, '--module', module, '--target', 'ES2022',
          '--lib', 'ES2022,DOM,DOM.Iterable', '--types', 'node', '--resolveJsonModule', 'installed.ts',
        ])
      }
      const immutable = inventory(join(cwd, 'node_modules'))
      let afterHydration = null
      if (mode === 'snapshot') {
        const hostAsset = join(cwd, 'public', versioned)
        assert.ok(!existsSync(hostAsset), 'host hydration preceded install baseline')
        mkdirSync(dirname(hostAsset), { recursive: true })
        verifySdk(manifest, local, '--binary', hostAsset)
        rmSync(local)
        afterHydration = inventory(join(cwd, 'node_modules'))
        assert.equal(afterHydration, immutable)
      }
      for (const [file, args] of [
        ['Book.idml', ['tests/fixtures/writers/repeated-logo.py', '2']],
        ['house.docx', ['tests/fixtures/writers/reference.py', 'docx']],
      ]) {
        writeFileSync(join(cwd, file), execFileSync('python3', args, { cwd: root }))
        copyFileSync(join(cwd, file), join(cwd, 'public', file))
      }
      for (const directory of ['image-input', 'public']) {
        const target = join(cwd, directory)
        mkdirSync(join(target, 'Links'), { recursive: true })
        writeFileSync(join(target, 'Plate.idml'),
          execFileSync('python3', ['tests/fixtures/writers/repeated-logo.py', '0', 'tiff'], { cwd: root }))
        copyFileSync(join(root, 'tests/fixtures/images/rgb.tif'), join(target, 'Links/plate.tif'))
      }
      writeFileSync(join(cwd, 'profile.json'), JSON.stringify(profile.cli))
      writeFileSync(join(cwd, 'mapping.json'), JSON.stringify(mapping))
      const wasmUrl =
        mode === 'full'
          ? 'import {defaultIdmlWasmUrl as wasm} from "@spectral_labs/idmlflow/wasm-url"'
          : 'const wasm=new URL("/' + versioned + '/idmlflow_bg.wasm",location.href)'
      const src = `import {collectAssembly,createIdmlClient,createPandocAstPort,createQualifiedBrowserRuntime,projectDocument,runtimeProfiles,type ProjectedArtifact} from "@spectral_labs/idmlflow"
import type {Limits,MappingProfile} from "@spectral_labs/idmlflow/contracts"
${wasmUrl}
const limits: Limits=runtimeProfiles.cli.engine, mapping: MappingProfile=${JSON.stringify(mapping)}
const bytes=async (url:string,signal?:AbortSignal)=>new Uint8Array(await (await fetch(url,{signal})).arrayBuffer())
let imageLoads=0
const budget = runtimeProfiles.cli.pandoc
const loadPandocWasm = (signal?: AbortSignal) => bytes('/external/pandoc.wasm', signal)
function markdownProof(out: ProjectedArtifact) {
  return {
    artifact: Array.from(out.bytes),
    engineVersion: out.receipt.runtime.engine.engineVersion,
    artifactPin: out.receipt.artifact,
    media: out.receipt.media,
    files: Object.fromEntries(Object.entries(out.files).map(([path, bytes]) => [path, Array.from(bytes)])),
  }
}
async function projectChapter() {
  const assembly = await collectAssembly([{ relativePath: 'Book.idml', file: new Blob([await bytes('/Book.idml')]) }], { limits })
  const client = createIdmlClient({ limits, wasmAssetUrl: wasm })
  const port = createPandocAstPort({ budget, loadPandocWasm })
  try {
    const chapter = assembly.documents[0]
    const input = await chapter.openInput()
    const doc = (await client.open(input).finally(input.release)).value
    const editorial = (await client.buildEditorial(doc, {})).value
    const mapped = (await client.applyMapping(editorial, mapping)).value
    const result = await projectDocument(client, mapped, { format: 'markdown' }, port, chapter.resourceHost, {
      budget, markdownMediaDirectory: 'media',
    })
    return markdownProof(result)
  } finally {
    assembly.dispose()
    await port.dispose()
    await client.dispose()
  }
}
const runtime=createQualifiedBrowserRuntime({limits,profile:runtimeProfiles.browser,budget:runtimeProfiles.cli.pandoc,
   wasmAssetUrl:wasm,loadPandocWasm,
   loadImageMagickWasm:signal=>{imageLoads++;return bytes('/external/magick.wasm',signal)}})
async function proof(){
 try{
   const book=await bytes('/Book.idml'),ref=await bytes('/house.docx')
   const files=[{relativePath:'Book.idml',file:new Blob([book])}]
   const markdown=markdownProof(await runtime.convert(files,mapping,{format:'markdown'},{markdownMediaDirectory:'media'}))
   const out=await runtime.convert(files,mapping,{format:'docx'},
     {referenceDoc:{filename:'house.docx',bytes:ref},markdownMediaDirectory:'media'})
   if(Object.keys(out.files).length||out.receipt.media.some(m=>m.disposition!=='embedded'))throw Error('Lost embedded media')
   return {markdown,bytes:out.receipt.artifact.byteLength,engineVersion:out.receipt.runtime.engine.engineVersion,
     media:out.receipt.media.length,sha256:out.receipt.artifact.sha256,artifact:Array.from(out.bytes),imageLoads}
 }catch(error){await runtime.dispose();throw error}
}
async function convertTiff(){
 let out
 try{
   const files=await Promise.all(['Plate.idml','Links/plate.tif'].map(async relativePath=>
     ({relativePath,file:new Blob([await bytes('/'+relativePath)])})))
   out=await runtime.convert(files,mapping,{format:'docx'})
 }finally{await runtime.dispose()}
 return {receipt:out.receipt,artifact:Array.from(out.bytes),imageLoads,ownedAfterDispose:runtime.ownedBytes}
}
Object.assign(window,{proof:proof(),convertTiff,projectChapter})`
      writeFileSync(join(cwd, 'main.ts'), src)
      writeFileSync(
        join(cwd, 'index.html'),
        '<!doctype html><meta charset="utf-8"><script type="module" src="/main.ts"></script>',
      )
      mkdirSync(join(cwd, 'public/external'))
      copyFileSync(asset, join(cwd, 'public/external/pandoc.wasm'))
      copyFileSync(imageAsset, join(cwd, 'public/external/magick.wasm'))
      run('pnpm', [
        'exec',
        'tsc',
        '--noEmit',
        '--strict',
        '--skipLibCheck',
        '--module',
        'NodeNext',
        '--target',
        'ES2022',
        'main.ts',
      ])
      run('pnpm', ['exec', 'vite', 'build', '--target', 'esnext'])
      const browser = await runInstalledBrowser(cwd)
      assert.deepEqual(browser.chapter, browser.output.markdown)
      const { artifact, artifactPin, files, media, engineVersion } = browser.chapter
      const doc = Buffer.from(artifact)
      assert.deepEqual(artifactPin, { byteLength: doc.length, sha256: sha(doc) })
      assert.equal(engineVersion, delivery.engineVersion)
      const readback = execFileSync('python3', [join(root, 'tests/fixtures/writers/inspect_writer.py'), 'markdown'], { input: doc })
      const targets = JSON.parse(readback).imageRefs.map(uri => uri.split('/').map(decodeURIComponent).join('/'))
      assert.equal(targets.length, 2)
      assert.equal(targets[0], targets[1])
      assert.deepEqual(targets, media.map(m => m.location))
      assert.deepEqual(Object.keys(files).sort(), [...new Set(targets)].sort())
      for (const row of media) {
        assert.match(row.filename, /^media\/[^/]+\.png$/)
        assert.equal(row.disposition, 'linked')
        assert.equal(row.location, row.filename)
        assert.deepEqual(row.locations, [row.filename])
        const sidecar = Buffer.from(files[row.filename])
        assert.equal(sidecar.length, row.byteLength)
        assert.equal(sha(sidecar), row.sha256)
      }
      browser.markdown = { targets, artifact: artifactPin, media }
      delete browser.output.markdown
      delete browser.chapter
      const observed = Buffer.from(browser.output.artifact)
      delete browser.output.artifact
      assert.equal(sha(observed), browser.output.sha256)
      assert.equal(observed.length, browser.output.bytes)
      assert.equal(browser.output.engineVersion, delivery.engineVersion)
      const inspect = (bytes) =>
        JSON.parse(
          execFileSync(
            'python3',
            [join(root, 'tests/fixtures/writers/inspect-repeated.py'), 'docx'],
            {
              input: bytes,
            },
          ),
        )
      const facts = (bytes) =>
        JSON.parse(
          execFileSync(
            'python3',
            [join(root, 'tests/node/fixtures/package-facts.py'), 'docx', '--inventory'],
            { input: bytes },
          ),
        )
      browser.package = facts(observed)
      assert.equal(browser.package.members, Object.keys(browser.package.inventory).length)
      browser.readback = inspect(observed)
      assert.equal(browser.readback.drawingSha256.length, 2)
      const readImage = (bytes, receipt) => {
        assert.deepEqual(receipt.artifact, { byteLength: bytes.length, sha256: sha(bytes) })
        assert.equal(receipt.runtime.engine.engineVersion, delivery.engineVersion)
        assert.equal(receipt.media.length, 1)
        const media = receipt.media[0]
        assert.equal(media.disposition, 'embedded')
        assert.equal(media.derivation.sourceSha256, sha(readFileSync(join(cwd, 'image-input/Links/plate.tif'))))
        assert.equal(media.derivation.recipe, 'tiff-to-png-v1')
        assert.equal(media.derivation.assetSha256, imageManifest.wasm.sha256)
        assert.equal(media.derivation.outputSha256, '875cdaa72b55b2b509fb287e0e4de3908b9694f7f6d45b1e79b82ae1e25a0c30')
        const drawing = inspect(bytes)
        assert.deepEqual(drawing.drawingPaths, [media.location])
        assert.deepEqual(drawing.drawingSha256, [media.derivation.outputSha256])
        return drawing
      }
      const browserTiff = Buffer.from(browser.image.artifact)
      delete browser.image.artifact
      browser.image.readback = readImage(browserTiff, browser.image.receipt)
      const expected = delivery.inventory.find((r) => r.path === delivery.binary)
      assert.ok(browser.network.some((r) => r.sha256 === expected.sha256 && r.bytes === expected.bytes))
      assert.ok(browser.network.some((r) => r.sha256 === sha(readFileSync(asset))))
      assert.deepEqual(browser.network.filter(row => row.path.endsWith('/magick.wasm')), [{
        path: '/external/magick.wasm', bytes: imageManifest.wasm.bytes, sha256: imageManifest.wasm.sha256,
      }])
      if (mode === 'snapshot') {
        const full = JSON.parse(readFileSync(join(reportDir, 'full.json'))).browser
        assert.deepEqual(browser.markdown, full.markdown)
        assert.deepEqual(browser.readback, full.readback)
        assert.deepEqual(browser.package, full.package)
        assert.deepEqual(browser.image.readback, full.image.readback)
      }
      const cliEnv = { ...env, IDMLFLOW_PACKAGE_ROOT: installed, IDMLFLOW_NODE: process.execPath }
      run(bin, [
        'convert', '--input', 'image-input', '--limits', 'profile.json', '--mapping', 'mapping.json',
        '--format', 'docx', '--output-dir', 'converted-image', '--pandoc-wasm', asset, '--image-wasm', imageAsset,
      ], { env: cliEnv })
      const cliImage = JSON.parse(readFileSync(join(cwd, 'converted-image/Plate/receipt.json')))
      assert.deepEqual(readImage(readFileSync(join(cwd, 'converted-image/Plate/document.docx')), cliImage),
        browser.image.readback)
      let cli = null,
        node = null
      if (mode === 'full') {
        copyFileSync(join(root, 'tests/consumer/installed.mjs'), join(cwd, 'proof.mjs'))
        run(process.execPath, ['proof.mjs', asset, imageAsset, join(reportDir, 'node-installed.json')])
        node = JSON.parse(readFileSync(join(reportDir, 'node-installed.json')))
        assert.deepEqual(node.idmlWasm, { bytes: expected.bytes, sha256: expected.sha256 })
        assert.ok(node.rows.every(row => row.engineVersion === delivery.engineVersion))
        assert.deepEqual(readImage(readFileSync(join(cwd, 'node-image.docx')), node.image), browser.image.readback)
        const args = [
          'convert',
          '--input',
          'Book.idml',
          '--limits',
          'profile.json',
          '--mapping',
          'mapping.json',
          '--format',
          'docx',
          '--reference-doc',
          'house.docx',
          '--output-dir',
          'converted',
          '--pandoc-wasm',
          asset,
        ]
        const started = performance.now()
        run(bin, args, { env: cliEnv })
        const ms = performance.now() - started
        const receipt = JSON.parse(readFileSync(join(cwd, 'converted/Book/receipt.json')))
        assert.ok(receipt.media.length === 2 && receipt.media.every((m) => m.disposition === 'embedded'))
        const artifact = readFileSync(join(cwd, 'converted/Book/document.docx'))
        assert.deepEqual(receipt.artifact, { byteLength: artifact.length, sha256: sha(artifact) })
        assert.equal(receipt.runtime.engine.engineVersion, delivery.engineVersion)
        assert.deepEqual(inspect(artifact), browser.readback)
        const nodeOutput = readFileSync(join(cwd, 'node-output.docx'))
        assert.deepEqual(inspect(nodeOutput), browser.readback)
        const cliPackage = facts(artifact)
        const nodePackage = facts(nodeOutput)
        assert.deepEqual(cliPackage, browser.package)
        assert.deepEqual(nodePackage, browser.package)
        node.package = nodePackage
        node.delivery = { source: delivery.source.revision, archive: delivery.archive.sha256, manifest: sha(readFileSync(manifest)) }
        writeFileSync(join(reportDir, 'node-installed.json'), JSON.stringify(node, null, 2) + '\n')
        cli = {
          package: cliPackage,
          args: args.map((s) => (s === asset ? '<external verified Pandoc>' : s)),
          ms,
          artifact: receipt.artifact,
          helper: sha(readFileSync(join(installed, 'dist/node/pandoc-helper.js'))),
          sourceBuiltExecutable: sha(readFileSync(bin)),
        }
      }
      const afterRuntime = inventory(join(cwd, 'node_modules'))
      assert.equal(afterRuntime, immutable)
      writeFileSync(
        join(reportDir, mode + '.json'),
        JSON.stringify(
          {
            mode,
            archive: delivery.archive.sha256,
            source: delivery.source.revision,
            manifest: sha(readFileSync(manifest)),
            nodeModules: immutable,
            installedTree: { afterInstall: immutable, afterHydration, afterRuntime },
            masked: ['cargo', 'rustc', 'wasm-bindgen', 'git', 'gh'],
            freshStore: true,
            installedLock: sha(readFileSync(join(cwd, 'pnpm-lock.yaml'))),
            browser,
            cli,
            cliImage,
            nodeRows: node?.rows.length ?? null,
          },
          null,
          2,
        ) + '\n',
      )
    }
  } finally {
    rmSync(temp, { recursive: true, force: true })
  }
})
