import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { writeFile, mkdir } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { expect, test } from '@playwright/test'
import { bookFiles, budget, limits, mapping, mediaDirectoryBooks } from '../fixtures/projection-book.js'
import { inspectRepeated, inspectWriter } from '../fixtures/office-xml.js'
import type { PandocAstFormat } from '../../src/pandoc/port.js'

declare global { interface Window { projectionSdk: typeof import('../../src/index.js') } }
const digest = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex')
const inputs = bookFiles()
const imageHashes = inputs.slice(2).map(f => digest(Uint8Array.from(f.bytes))).sort()

test('browser runtime publishes a Markdown media directory', async ({ page }, info) => {
  const workers: string[] = []
  page.on('worker', worker => workers.push(worker.url()))
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => !!window.projectionSdk)
  const chapters = mediaDirectoryBooks()
  const result = await page.evaluate(async ({ chapters, limits, mapping, budget }) => {
    const sdk = window.projectionSdk
    const local = async (path: string, signal?: AbortSignal) => new Uint8Array(await (await fetch(path, { signal })).arrayBuffer())
    const runtime = sdk.createBrowserRuntime({
      hostPolicy: sdk.runtimeProfiles.browser, budget: { ...budget, maxFiles: 4 }, limits,
      wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
      loadPandocWasm: signal => local('/assets/pandoc/pandoc.wasm', signal),
      loadImageMagickWasm: signal => local('/assets/images/magick.wasm', signal),
    })
    type Options = Parameters<typeof runtime.convert>[3]
    const markdown = { format: 'markdown' as const }
    const convert = (chapter: keyof typeof chapters, options?: Options) => runtime.convert(
      chapters[chapter].map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) })), mapping, markdown, options)
    const record = (out: Awaited<ReturnType<typeof runtime.convert>>) => ({
      artifact: [...out.bytes], files: Object.fromEntries(Object.entries(out.files).map(([name, bytes]) => [name, [...bytes]])),
      receipt: structuredClone(out.receipt),
    })
    let reads = 0
    let directory: 'media' | undefined = 'media'
    const options: Options = Object.create({ get markdownMediaDirectory() { reads++; return directory } })
    let evidence
    try {
      const baseline = record(await convert('images'))
      const warm = runtime.ownedBytes
      const pending = convert('images', options)
      directory = undefined
      const optedIn = await pending
      const media = record(optedIn)
      const explicit = { markdownMediaDirectory: 'media' as const }
      const placeholders = record(await convert('placeholders', explicit))
      const empty = record(await convert('empty', explicit))
      // Later chapters own their output independently, even if a caller edits an earlier result.
      optedIn.bytes.fill(0)
      Object.values(optedIn.files)[0].fill(0)
      optedIn.receipt.media[0].locations.length = 0
      const mutable: Options = {}
      const next = convert('images', mutable)
      mutable.markdownMediaDirectory = 'media'
      const flatAgain = record(await next)
      evidence = { baseline, media, placeholders, empty, flatAgain, reads, warm, idle: runtime.ownedBytes }
    } finally { await runtime.dispose() }
    return { ...evidence, final: runtime.ownedBytes }
  }, { chapters, limits, mapping, budget })
  expect(workers.filter(url => url.includes('idml.worker'))).toHaveLength(1)
  expect(workers.filter(url => url.includes('pandoc.worker'))).toHaveLength(1)
  expect(workers.filter(url => url.includes('images.worker'))).toHaveLength(1)
  expect(result.reads).toBe(1)
  expect(result.idle).toBe(result.warm)
  expect(result.final).toBe(0)
  expect(result.flatAgain.artifact).toEqual(result.baseline.artifact)
  expect(result.flatAgain.files).toEqual(result.baseline.files)
  expect(result.flatAgain.receipt.media).toEqual(result.baseline.receipt.media)
  expect(result.flatAgain.receipt.preparation.session).not.toBe(result.baseline.receipt.preparation.session)
  const baseline = result.baseline.receipt.media
  const rows = result.media.receipt.media
  expect(rows).toHaveLength(5)
  expect(Object.keys(result.media.files).sort()).toEqual(Object.keys(result.baseline.files).map(name => 'media/' + name).sort())
  expect(Object.keys(result.media.files)).toHaveLength(4)
  for (const [index, row] of rows.entries()) {
    const filename = 'media/' + baseline[index].filename
    expect(filename).toMatch(/^media\/r-[a-z0-9.]+\.(?:png|jpg)$/)
    const bytes = Uint8Array.from(result.media.files[filename])
    expect(row).toEqual({ ...baseline[index], filename, location: filename, locations: [filename] })
    expect(bytes).toEqual(Uint8Array.from(result.baseline.files[baseline[index].filename!]))
    expect({ sha256: digest(bytes), byteLength: bytes.length }).toEqual({ sha256: row.sha256, byteLength: row.byteLength })
    if (!row.derivation) expect(digest(bytes)).toBe(digest(Uint8Array.from(chapters.images.find(f => f.name === row.path)!.bytes)))
  }
  const png = rows.filter(row => row.path?.endsWith('/photo.png'))
  expect(png).toHaveLength(2)
  expect(new Set(png.map(row => row.origin!.id)).size).toBe(2)
  expect(new Set(png.map(row => row.sha256)).size).toBe(2)
  expect(new Set(png.map(row => row.filename)).size).toBe(2)
  expect(rows.find(row => row.mediaType === 'image/jpeg')).toMatchObject({ path: 'Links/Épreuve %#.jpg',
    originalReference: 'file:///Archive/Links/%C3%89preuve%20%25%23.jpg' })
  const plates = rows.filter(row => row.derivation)
  expect(plates).toHaveLength(2)
  expect(plates[0].derivation).toEqual(plates[1].derivation)
  expect(plates[0].sha256).toBe('875cdaa72b55b2b509fb287e0e4de3908b9694f7f6d45b1e79b82ae1e25a0c30')
  expect(plates[0].filename).toBe(plates[1].filename)
  expect(plates[0].placement).not.toBe(plates[1].placement)
  expect(result.placeholders.receipt.media).toHaveLength(5)
  for (const row of result.placeholders.receipt.media) {
    expect(row).toMatchObject({ disposition: 'placeholder', filename: null, location: null, locations: [] })
  }
  expect(result.empty.receipt.media).toEqual([])
  expect(result.placeholders.files).toEqual({})
  expect(result.empty.files).toEqual({})
  for (const key of ['baseline', 'media', 'placeholders', 'empty', 'flatAgain'] as const) {
    const { artifact, files, receipt } = result[key]
    const bytes = Uint8Array.from(artifact)
    const seen = inspectWriter(bytes, 'markdown')
    const names = receipt.media.flatMap(row => row.filename === null ? [] : [row.filename])
    expect(seen.imageRefs).toEqual(names)
    expect(seen.imageRefs.map(uri => uri.split('/').map(decodeURIComponent).join('/'))).toEqual(names)
    expect(receipt.artifact).toEqual({ sha256: digest(bytes), byteLength: bytes.length })
    const dir = info.outputPath('media-directory', key)
    await mkdir(dir, { recursive: true })
    await writeFile(join(dir, 'chapter.md'), bytes)
    await writeFile(join(dir, 'readback.json'), JSON.stringify({ receipt, seen }, null, 2))
    for (const [name, data] of Object.entries(files)) {
      const path = join(dir, name)
      await mkdir(dirname(path), { recursive: true })
      await writeFile(path, Uint8Array.from(data))
    }
  }
})

test('flat_names_keep_two_images, unsupported_media_keeps_caption, office_custom_styles_are_real', async ({ page }, info) => {
  const workers: string[] = []
  page.on('worker', w => workers.push(w.url()))
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => typeof window.projectionSdk === 'object')
  const refs = Object.fromEntries(['docx', 'odt'].map(format => [format,
    [...execFileSync('python3', ['tests/fixtures/writers/reference.py', format])]]))
  const results = await page.evaluate(async ({ inputs, limits, mapping, budget, refs }) => {
    const sdk = window.projectionSdk
    if (typeof sdk.projectDocument !== 'function') throw Error('Missing projectDocument export')
    const source = await sdk.collectAssembly(inputs.map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) })), { limits })
    const client = sdk.createIdmlClient({ limits, wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href) })
    const port = await window.createPort()
    try {
      const file = source.documents.find(f => f.relativePath === 'Book.idml')!
      const id = (await client.open(await file.openInput())).value
      const editorial = (await client.buildEditorial(id, {})).value
      const mapped = (await client.applyMapping(editorial, mapping)).value
      const outputs = []
      for (const [format, reference] of [['docx', false], ['docx', true], ['odt', true], ['markdown', false], ['epub', false]] as const) {
        const referenceDoc = reference ? { filename: 'References/Édition.' + format, bytes: Uint8Array.from(refs[format]) } : undefined
        const out = await sdk.projectDocument(client, mapped, { format, metadata: format === 'markdown' ? {} : { title: { kind: 'MetaString', value: 'Meridian atlas qualification' }, lang: { kind: 'MetaString', value: 'en' } } }, port, file.resourceHost, { budget, referenceDoc })
        const files = Object.fromEntries(Object.entries(out.files).map(([name, bytes]) => [name, [...bytes]]))
        outputs.push({ files, key: format + (reference ? '-reference' : ''), format, bytes: [...out.bytes], receipt: out.receipt, diagnostics: out.diagnostics })
      }
      if (source.ownedBytes !== 0) throw Error('Unreleased assembly lease')
      return outputs
    } finally { await port.dispose(); await client.dispose(); source.dispose() }
  }, { inputs, limits, mapping, budget, refs })
  expect(workers.filter(url => url.includes('idml.worker'))).toHaveLength(1)
  expect(workers.filter(url => url.includes('pandoc.worker'))).toHaveLength(1)
  const dir = info.outputPath('writers')
  await mkdir(dir, { recursive: true })
  for (const { key, format, bytes, receipt, diagnostics, files } of results) {
    const data = Uint8Array.from(bytes)
    const artifact = join(dir, key + '.' + (format === 'markdown' ? 'md' : format))
    for (const [name, sidecar] of Object.entries(files)) await writeFile(join(dir, name), Uint8Array.from(sidecar))
    await writeFile(artifact, data)
    await writeFile(artifact + '.receipt.json', JSON.stringify({ receipt, diagnostics }, null, 2))
  }
  for (const { key, format, bytes, receipt, files } of results) {
    const data = Uint8Array.from(bytes)
    const artifact = join(dir, key + '.' + (format === 'markdown' ? 'md' : format))
    expect(receipt.artifact.sha256).toBe(digest(data))
    expect(receipt.media[0].originalPath).toBe('Links/plate.tif')
    expect(receipt.media[0].disposition).toBe('placeholder')
    expect(receipt.math).toHaveLength(1)
    expect(receipt.math[0].tex).toBe('\\frac{x}{2}')
    const seen = inspectWriter(data, format as PandocAstFormat)
    await writeFile(artifact + '.inspection.json', JSON.stringify(seen, null, 2))
    expect(seen.placeholderText).toContain('plate.tif')
    for (const marker of ['Archival plate caption', 'co\u00adoperate', '12\u202f345', 'Links/east/photo.png']) expect(seen.text).toContain(marker)
    expect(seen.note).toContain('Footnote on tides')
    for (const feature of ['heading', 'merged', 'nested', 'equation'] as const) expect(seen[feature], key + ' ' + feature).toBe(true)
    if (format === 'markdown') {
      expect(Object.keys(files).sort()).toEqual([...seen.imageRefs].sort())
      expect(Object.values(files).map(data => digest(Uint8Array.from(data))).sort()).toEqual(imageHashes)
    } else {
      expect(Object.keys(files)).toHaveLength(0)
      for (const item of receipt.media.filter(m => m.disposition === 'embedded')) {
        expect(seen.media).toContainEqual({path:item.location, sha256:item.sha256})
      }
      if (format === 'docx') {
        const docxMediaEntries = seen.media.filter(f => f.path.startsWith('word/media/'))
        expect(docxMediaEntries).toHaveLength(2)
      }
      expect(seen.media.map(f => f.sha256).sort()).toEqual(imageHashes)
      expect(new Set(seen.imageRefs).size).toBe(2)
    }
    if (format === 'markdown') {
      expect(seen.imageRefs.sort()).toEqual(receipt.media.flatMap(m => m.filename ? [m.filename] : []).sort())
    }
    if (format === 'docx' || format === 'odt') {
      expect(seen.styles).toEqual({ epigraph: format === 'docx' ? 'Epigraph' : 'IDML-P-epigraph', term: 'IDML-C-term' })
      if (key.includes('reference')) expect(seen.referenceColor?.toLowerCase()).toBe('275445')
    } else {
      expect(seen.classNames).toEqual(expect.arrayContaining(['epigraph', 'term']))
      if (format === 'epub') expect(seen.chapterHref).toMatch(/ch002.xhtml/)
    }
  }
})

test('office_custom_styles_are_real', async ({ page }) => {
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => typeof window.projectionSdk === 'object')
  const reference = [...execFileSync('pandoc', ['--print-default-data-file=reference.odt'])]
  const proof = await page.evaluate(async ({ inputs, limits, mapping, budget, reference }) => {
    const sdk = window.projectionSdk
    const source = await sdk.collectAssembly(inputs.map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) })), { limits })
    const file = source.documents.find(f => f.relativePath === 'Book.idml')!
    const client = sdk.createIdmlClient({ limits, wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href) })
    const port = await window.createPort()
    async function refusal(job: Promise<unknown>) {
      try { await job; return null }
      catch (error) { return (error as { diagnostic?: { code: string; message: string } }).diagnostic }
    }
    try {
      const doc = (await client.open(await file.openInput())).value
      const editorial = (await client.buildEditorial(doc, {})).value
      const roles = (await client.applyMapping(editorial, mapping)).value
      const missing = await refusal(sdk.projectDocument(client, roles, { format: 'odt' }, port, file.resourceHost, {
        budget,
        referenceDoc: { filename: 'missing-styles.odt', bytes: Uint8Array.from(reference) }
      }))
      const noReference = await refusal(sdk.projectDocument(client, roles, { format: 'odt' }, port, file.resourceHost, { budget }))
      const metadata = { title: { kind: 'MetaString' as const, value: 'This metadata would be omitted' } }
      const markdown = await refusal(sdk.projectDocument(client, roles, { format: 'markdown', metadata }, port, file.resourceHost, { budget }))
      const plain = (await client.applyMapping(editorial, { ...mapping, rules: mapping.rules!.map(r => ({ ...r, roles: [] })) })).value
      const baseline = await sdk.projectDocument(client, plain, { format: 'odt' }, port, file.resourceHost, { budget })
      const ast = {
        'pandoc-api-version': [1, 23, 1, 1] as const, meta: { title: { t: 'MetaString', c: metadata.title.value } }, blocks: [
          { t: 'Para', c: [{ t: 'Math', c: [{ t: 'InlineMath' }, '\\unknownXYZ{x}'] }] },
        ]
      }
      const rendered = (await port.exportAst(ast, 'markdown', { budget })).bytes
      const fallback = await refusal(port.exportAst(ast, 'epub', { budget }))
      const dropped = await refusal(port.exportAst({
        ...ast, blocks: [
          { t: 'RawBlock', c: ['latex', 'content which cannot be published by this writer'] },
        ]
      }, 'epub', { budget }))
      return {
        missing, noReference, markdown, dropped, baseline: baseline.receipt.artifact.byteLength,
        markdownText: new TextDecoder().decode(rendered), fallback, owned: source.ownedBytes
      }
    } finally { await port.dispose(); await client.dispose(); source.dispose() }
  }, { inputs, limits, mapping, budget, reference })
  expect(proof.missing).toMatchObject({ code: 'unsupported_rule', message: expect.stringMatching(/reference style/) })
  expect(proof.noReference).toMatchObject({ code: 'unsupported_rule' })
  expect(proof.markdown).toMatchObject({ code: 'unsupported_rule', message: expect.stringMatching(/metadata/i) })
  expect(proof.baseline).toBeGreaterThan(1000)
  expect(proof.markdownText).not.toContain('This metadata would be omitted')
  expect(proof.fallback).toMatchObject({ code: 'conversion_failed', message: expect.stringMatching(/TeX math/) })
  expect(proof.dropped).toMatchObject({ code: 'conversion_failed' })
  expect(proof.owned).toBe(0)

  const composed = await page.evaluate(async ({ inputs, mapping, limits, budget }) => {
    const sdk = window.projectionSdk
    const runtime = sdk.createBrowserRuntime({
      hostPolicy: sdk.runtimeProfiles.browser, limits, budget,
      wasmAssetUrl: new URL('/wasm/idmlflow_bg.wasm', location.href),
      loadPandocWasm: async signal => new Uint8Array(await (await fetch('/assets/pandoc/pandoc.wasm', { signal })).arrayBuffer()),
    })
    try {
      const files = inputs.map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) }))
      const style = { family: 'paragraph' as const, roles: ['epigraph'], name: 'Opening Quotation' }
      const pending = runtime.convert(files, mapping, { format: 'docx' }, { wordStyleNames: [style] })
      style.name = 'Changed during conversion'
      style.roles[0] = 'different'
      return [...(await pending).bytes]
    } finally { await runtime.dispose() }
  }, { inputs, mapping, limits, budget })
  expect(inspectWriter(Uint8Array.from(composed), 'docx').styles.epigraph).toBe('Opening Quotation')
})

test('writer metadata and repeated native images survive actual per-format readback', async ({ page }, info) => {
  const workers: string[] = []
  page.on('worker', worker => workers.push(worker.url()))
  await page.goto('/tests/browser/fixture.html')
  await page.waitForFunction(() => !!window.projectionSdk)
  const books = [0,2].map(n => [...execFileSync('python3',['tests/fixtures/writers/repeated-logo.py',String(n)])])
  const evidence = await page.evaluate(async ({books,limits,budget}) => {
    const sdk = window.projectionSdk
    const client = sdk.createIdmlClient({limits, wasmAssetUrl:new URL('/wasm/idmlflow_bg.wasm',location.href)})
    const port = await window.createPort()
    const host = {read:async () => { throw Error('Unexpected external resource') }}
    const scalar = (value:string) => ({kind:'MetaString' as const,value})
    const standard = {title:scalar('Register of tides'), lang:scalar('fr')}
    const custom = {'archive-shelf-mark':scalar('Rare books 42')}
    const nested = {'archive-description':{kind:'MetaMap' as const,value:{description:scalar('Nested value')}}}
    const outputs = [], refusals = [], controls = []
    try {
      const mapped = []
      for (const bytes of books) {
        const id = (await client.open({bytes:Uint8Array.from(bytes),manifest:[]})).value
        const ed = (await client.buildEditorial(id,{})).value
        mapped.push((await client.applyMapping(ed,{name:'Body',rules:[
          {source:{category:'paragraph',name:'Body'},target:{kind:'Para'}},
        ]})).value)
      }
      for (const format of ['docx','odt','epub'] as const) {
        const metadata = format === 'epub' ? standard : {...standard,...custom}
        for (const [key, request] of [['nested',nested], ...(format === 'epub' ? [['custom',custom] as const] : [])] as const) {
          let calls = 0
          const observe = {...port,exportAst:(...args:Parameters<typeof port.exportAst>) => { calls++; return port.exportAst(...args) }}
          try {
            await sdk.projectDocument(client,mapped[0],{format,metadata:request},observe,host,{budget})
            refusals.push({format,key,calls,code:'published'})
          } catch (e) { refusals.push({format,key,calls,code:(e as sdkError).diagnostic?.code}) }
        }
        const out = await sdk.projectDocument(client,mapped[0],{format,metadata},port,host,{budget})
        outputs.push({format,kind:'metadata',data:[...out.bytes],files:[],media:out.receipt.media})
        let calls = 0
        const changed = {...port, exportAst:(...[ast, writer, options]:Parameters<typeof port.exportAst>) => {
          calls++
          return port.exportAst({...ast,meta:{...ast.meta,title:{t:'MetaString',c:'Changed title'},
            'archive-shelf-mark':{t:'MetaString',c:'Changed property'}}}, writer, options)
        }}
        const check = format === 'epub' ? {title:standard.title} : custom
        try {
          await sdk.projectDocument(client,mapped[0],{format,metadata:check},changed,host,{budget})
          refusals.push({format,key:'changed-value',calls,code:'published'})
        } catch (e) { refusals.push({format,key:'changed-value',calls,code:(e as sdkError).diagnostic?.code}) }
        // Exercise the verifier independently of VFS naming with one genuine writer drawing for two native placements.
        const prepared = (await client.preparePandoc(mapped[1],{format})).value
        const two = prepared.resources.map(({bytes,...r}) => ({...r,filename:'logo.png',originalPath:r.originalReference,
          byteLength:bytes!.length,location:null,locations:[],disposition:'embedded' as const}))
        const png = Uint8Array.from(prepared.resources[0].bytes!)
        await client.releaseStage({kind:'preparation',id:prepared.id})
        const image = { t:'Image',c:[['',[],[]],[],['logo.png','']] }
        const module = '/dist/projection-files.js'
        const {verifyPackage}: typeof import('../../src/projection-files.js') = await import(/* @vite-ignore */ module)
        for (const count of [1,2]) {
          const {bytes} = await port.exportAst({'pandoc-api-version':[1,23,1,1],meta:{},blocks:Array.from({length:count},()=>({t:'Para',c:[image]}))},format,{budget,files:{'logo.png':png}})
          let code = 'published'
          try { await verifyPackage(Uint8Array.from(bytes),format,two,new Map(),budget,new AbortController().signal) }
          catch (e) { code = (e as sdkError).diagnostic?.code ?? 'unknown' }
          controls.push({format,count,code,data:[...bytes]})
        }
        let files: string[] = []
        const observeFiles = {...port,exportAst:(...args:Parameters<typeof port.exportAst>) => {
          files = Object.keys(args[2].files ?? {})
          return port.exportAst(...args)
        }}
        const logos = await sdk.projectDocument(client,mapped[1],{format,metadata},observeFiles,host,{budget})
        outputs.push({format,kind:'repeated',data:[...logos.bytes],files,media:logos.receipt.media})
      }
      return {outputs,refusals,controls}
    } finally { await port.dispose(); await client.dispose() }
    type sdkError = {diagnostic?:{code:string}}
  }, {books,limits,budget})
  expect(workers.filter(url => url.includes('idml.worker'))).toHaveLength(1)
  expect(workers.filter(url => url.includes('pandoc.worker'))).toHaveLength(1)
  const dir = info.outputPath('fix1')
  await mkdir(dir,{recursive:true})
  const readbacks = []
  const formats = ['docx', 'odt', 'epub']
  const requiredOutputs = formats.flatMap(format => ['metadata.' + format, 'repeated.' + format])
  expect(evidence.outputs.map(result => result.kind + '.' + result.format).sort()).toEqual(requiredOutputs.sort())
  for (const result of evidence.outputs) {
    expect(result.data.length, result.kind + '.' + result.format + ' bytes').toBeGreaterThan(0)
    const data = Uint8Array.from(result.data)
    const seen = inspectRepeated(data,result.format)
    readbacks.push({case:result.kind,format:result.format,sha256:digest(data),seen,files:result.files,media:result.media})
    await writeFile(join(dir,result.kind+'.'+result.format),data)
    expect(seen.title).toBe('Register of tides')
    expect(seen.language).toBe('fr')
    expect(seen.shelfmark).toEqual(result.format==='epub'?[]:['Rare books 42'])
    if (result.kind === 'repeated') {
      expect(result.files).toHaveLength(1)
      expect(result.media.map(m=>m.filename)).toEqual([result.files[0],result.files[0]])
      expect(new Set(result.media.map(m=>m.origin?.id)).size).toBe(2)
      expect(new Set(result.media.map(m=>m.placement)).size).toBe(2)
      expect(seen.drawingSha256).toEqual(result.media.map(m=>m.sha256))
    }
  }
  const requiredControls = formats.flatMap(format => ['control-1.' + format, 'control-2.' + format])
  expect(evidence.controls.map(row => 'control-' + row.count + '.' + row.format).sort()).toEqual(requiredControls.sort())
  for (const {format,count,data,code} of evidence.controls) {
    expect(data.length, 'control-' + count + '.' + format + ' bytes').toBeGreaterThan(0)
    const bytes = Uint8Array.from(data)
    const seen = inspectRepeated(bytes,format)
    readbacks.push({case:'use-control',count,code,format,sha256:digest(bytes),seen})
    await writeFile(join(dir,'control-'+count+'.'+format),bytes)
    expect(seen.drawingPaths).toHaveLength(count)
    if (count===2 && format==='docx') {
      expect(new Set(seen.drawingPaths).size).toBe(1)
      expect(seen.drawingRelationships).toHaveLength(2)
      expect(new Set(seen.drawingRelationships).size).toBe(1)
    }
    expect.soft(code,format+' '+count+' drawings for two placements').toBe(count===1?'conversion_failed':'published')
  }
  await writeFile(join(dir,'readback.json'),JSON.stringify({readbacks,refusals:evidence.refusals},null,2))
  for (const row of evidence.refusals) expect.soft(row).toMatchObject({calls:row.key==='changed-value'?1:0,code:'unsupported_rule'})
})
