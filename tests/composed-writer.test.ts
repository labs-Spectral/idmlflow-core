import { expect, test, vi } from 'vitest'
import { execFileSync, spawnSync } from 'node:child_process'
import { png, zip } from './fixtures/assembly.js'
import { budget } from './fixtures/projection-book.js'
import { createRuntimeBudget } from '../src/runtime-accounting.js'
import * as projection from '../src/projection.js'
import type { PandocAstPort } from '../src/pandoc/port.js'

const enc = new TextEncoder()
const document = (blocks: unknown[] = []) => ({ 'pandoc-api-version': [1, 23, 1, 1], meta: {}, blocks })
const emptyFiles = () => ({ files: {}, paths: new Map(), media: [] })
const text = 'urn:oasis:names:tc:opendocument:xmlns:text:1.0', office = 'urn:oasis:names:tc:opendocument:xmlns:office:1.0'
const style = 'urn:oasis:names:tc:opendocument:xmlns:style:1.0', xlink = 'http://www.w3.org/1999/xlink'
const word = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
const rels = 'http://schemas.openxmlformats.org/package/2006/relationships'
const xml = (entries: string[][]) => zip(entries.map(([name, data]) => [name, enc.encode(data)]))
const odt = (settings = '', styles = '', header = '') => xml([
  ['mimetype', 'application/vnd.oasis.opendocument.text'],
  ['styles.xml', `<o:document-styles xmlns:o="${office}" xmlns:t="${text}" xmlns:s="${style}" xmlns:x="${xlink}"><o:styles>${settings}${styles}</o:styles><o:master-styles><s:master-page s:name="Standard"><s:header>${header}</s:header></s:master-page></o:master-styles></o:document-styles>`],
])
const docx = (part: string, content: string) => xml([
  ['[Content_Types].xml','<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>'],
  ['word/document.xml',`<w:document xmlns:w="${word}"><w:body/></w:document>`], [part,content],
])
const role = { t: 'Div', c: [['', ['epigraph'], []], [{ t: 'Para', c: [{t:'Str',c:'Quote'}] }]] }
const type = (kind: string) => `<s:style s:name="IDML-P-epigraph" s:family="${kind}"/>`
const config = (attrs: string) => `<t:notes-configuration t:note-class="footnote" ${attrs}/>`
const link = (url: string) => `<Relationships xmlns="${rels}"><Relationship Id="rId34" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" TargetMode="External" Target="${url}"/></Relationships>`
const exportAst = vi.fn()
const port = {exportAst} as unknown as PandocAstPort
const accounting = createRuntimeBudget(32_000_000)
function run(format: 'docx'|'odt'|'markdown', bytes?: Uint8Array, blocks: unknown[] = [], write = false) {
  return projection.withPreparedWriter({format}, port, {budget, accounting,
    ...(bytes && {referenceDoc: {filename:'House.'+format, bytes}})},
    async () => ({ast:document(blocks), metadata:{}, paragraphs:[], capabilities:[], resourceCount:0, resolveFiles:async () => emptyFiles()}),
    async ready => write ? ready.write(e => ({receipt:{artifact:e.artifact}, diagnostics:[]})) : ready.reference)
}

test.each([
  ['odt',odt(config('t:start-numbering-at="chapter"')), 'styles.xml','composition-note-numbering'],
  ['odt',odt(config('t:start-value="1"')), 'styles.xml','composition-note-numbering'],
  ['odt',odt('', '', '<t:p><t:a x:href="https://source.invalid/Boo%6b.INDD#p">Book</t:a></t:p>'), 'styles.xml','composition-unsafe-link'],
  ['docx', docx('word/_rels/header3.xml.rels',link('file:///shares/Book.indb')), 'word/_rels/header3.xml.rels','composition-unsafe-link'],
  ['docx', docx('word/header1.xml',`<w:hdr xmlns:w="${word}"><w:p><w:fldSimple w:instr='HYPERLINK "Book.indd"'/></w:p></w:hdr>`), 'word/header1.xml','composition-unsafe-field'],
  ['docx', docx('word/header1.xml',`<w:hdr xmlns:w="${word}"><w:p><w:r><w:instrText>HYPER</w:instrText></w:r><w:r><w:instrText>LINK "Book.indd"</w:instrText></w:r></w:p></w:hdr>`), 'word/header1.xml','composition-unsafe-field'],
  ['docx', docx('word/settings.xml',`<w:settings xmlns:w="${word}"><w:footnotePr><w:numRestart w:val="eachPage"/></w:footnotePr></w:settings>`), 'word/settings.xml','composition-note-numbering'],
] as const)('preflight rejects incompatible %s part %#', async (format, reference, part, code) => {
  await expect(run(format, reference)).rejects.toMatchObject({diagnostic:{code, part}})
  expect(accounting.ownedBytes).toBe(0)
})

test('preflight requires a named paragraph style in the correct ODT style collection', async () => {
  for (const bad of [odt('', type('text')), odt('', '', type('paragraph')), odt('', type('paragraph').repeat(2))])
    await expect(run('odt', bad, [role])).rejects.toMatchObject({diagnostic:{code:'composition-reference-style',part:'styles.xml'}})
  const good = odt(config('t:start-numbering-at="document" t:start-value="0"'), type('paragraph'))
  const result = run('odt', good, [role])
  good.fill(0)
  await expect(result).resolves.toMatchObject({originalPath:'House.odt',sha256:expect.stringMatching(/^[a-f0-9]{64}$/)})
  expect(accounting.ownedBytes).toBe(0)
})

test.skipIf(!spawnSync('pandoc',['--version'],{encoding:'utf8'}).stdout?.startsWith('pandoc 3.9\n'))('preflight admits the pinned writer references including their default note numbering', async () => {
  for (const format of ['odt','docx'] as const) {
    const bytes = execFileSync('pandoc',['--print-default-data-file=reference.'+format])
    await expect(run(format, bytes)).resolves.toMatchObject({originalPath:'House.'+format})
    if (format === 'odt') {
      await expect(run(format, bytes, [role])).rejects.toMatchObject({diagnostic:{code:'composition-reference-style'}})
      const house = execFileSync('python3',['tests/fixtures/writers/reference.py','odt'])
      await expect(run(format, house, [role])).resolves.toMatchObject({originalPath:'House.odt'})
    }
  }
})

test('raw content is a composed preflight blocker before publication', async () => {
  for (const block of [
    { t: 'RawBlock', c: ['html', '<p>verbatim</p>'] },
    { t: 'Para', c: [{ t: 'RawInline', c: ['html', ' '] }] },
  ]) await expect(run('markdown', undefined, [block]))
    .rejects.toMatchObject({ diagnostic: { code: 'composition-raw-content' } })
  expect(exportAst).not.toHaveBeenCalled()
})

test('final Office output is checked independently of its admitted reference', async () => {
  exportAst.mockResolvedValueOnce({runtimeVersion:'3.9',mimeType:'application/vnd.oasis.opendocument.text',
    stderr:'',bytes:odt('', '', '<t:p><t:a x:href="book.indb">Book</t:a></t:p>')})
  await expect(run('odt', odt(), [], true)).rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part:'styles.xml'}})
  expect(accounting.ownedBytes).toBe(0)
})

test.each([
  ['ODT section footnotes restart independently', odt('', '<s:style s:name="Sect" s:family="section"><s:section-properties>' + config('t:start-value="0"') + '</s:section-properties></s:style>'), 'composition-note-numbering'],
  ['an XML base can redirect a local bookmark', odt('', '', '<t:p xml:base="https://host.invalid/source.indd"><t:a x:href="#p">Saved</t:a></t:p>'), 'composition-unsafe-link'],
] as const)('%s', async (_label, reference, code) => {
  await expect(run('odt', reference)).rejects.toMatchObject({diagnostic:{code,part:'styles.xml'}})
})

test('preflight rejects aliases lacking an owned flat file and enforces file slots for assembled input', async () => {
  const bytes = new Uint8Array([1])
  const ast = document([{t:'Para', c:[{t:'Image',c:[['',[],[]],[],['native.png','']]}]}])
  const check = (files: Record<string,Uint8Array<ArrayBuffer>>, dest: string, slots: number) =>
    projection.withPreparedWriter({format:'markdown'}, port, {budget:{...budget,maxFiles:slots}},
      async () => ({ast,metadata:{},paragraphs:[],capabilities:[],resourceCount:1,
        resolveFiles:async () => ({files, paths:new Map([['native.png',dest]]),media:[]})}), async () => true)
  await expect(check({}, 'absent.png', 1)).rejects.toMatchObject({diagnostic:{code:'invalid_contract'}})
  await expect(check({'../x.png':bytes}, '../x.png', 1)).rejects.toMatchObject({diagnostic:{code:'invalid_contract'}})
  await expect(check({'x.png':bytes, 'y.png':bytes}, 'x.png', 1)).rejects.toMatchObject({diagnostic:{code:'limit_exceeded'}})
})

test('a malformed host refusal raises a resource contract error', async () => {
  const {readManifest} = await import('../src/projection-files.js')
  const request = {jobId:1, sessionId:'s', generation:1, purpose:'image' as const, maxBytes:1, resourceId:'x'}
  for (const response of [null, {...request, status:'missing'}, {...request,status:'invalid',diagnostic:{}}])
    await expect(readManifest({read:async () => response as never},request,new AbortController().signal))
      .rejects.toMatchObject({diagnostic:{code:'invalid_contract'}})
})

test('checking and writing both rebase the verified flat table, and only writing snapshots sidecars', async () => {
  const {projectionFiles,sha256} = await import('../src/projection-files.js')
  const hash = await sha256(png)
  const path = 'native/photo.png'
  const source = {part:'Stories/Chapter.xml',nativeId:'pic',locator:{line:1,column:1,unit:'unicodeScalar' as const}}
  const resource = {origin:{kind:'embedded' as const,id:1},placement:1,graphicNode:1,shapeNode:1,
    alternative:null,captionNode:null,matchedBy:null,originalReference:null,path,mediaType:'image/png',
    placeholder:null,source,sha256:hash,bytes:[...png]}
  const run = async (publish: boolean) => {
    let slices = 0
    const projected = await projection.withPreparedWriter({format:'markdown'}, {
      ...port, async exportAst(ast, _format, {files}) {
        const key = Object.keys(files!)[0]
        expect(JSON.stringify(ast.blocks)).toContain('"media/'+key+'"')
        files![key].fill(0)
        return {runtimeVersion:'3.9',mimeType:'text/markdown',bytes:enc.encode('photo'),stderr:''}
      }
    }, {budget,accounting,markdownMediaDirectory:'media'}, async ({signal}) => ({
      ast:document([{t:'Para', c:[{t:'Image',c:[['',[],[]],[],[path,'']]}]}]),
      metadata:{}, paragraphs:[],capabilities:[],resourceCount:1,
      async resolveFiles(remaining, slots) {
        const table = await projectionFiles([resource],{read:async () => {throw Error('Embedded')}},1,'markdown',remaining,slots,signal)
        const file = Object.values(table.files)[0]
        const copy = file.slice.bind(file)
        file.slice = (...args) => {slices++; return copy(...args)}
        return table
      }
    }), async ready => {
      if (!publish) return {checked:true}
      return ready.write(async ({files}) => ({receipt:{kind:'book',sidecarHash:await sha256(Object.values(files)[0])},diagnostics:[]}))
    })
    expect(accounting.ownedBytes).toBe(0)
    return {projected,slices}
  }
  await expect(run(false)).resolves.toMatchObject({projected:{checked:true},slices:0})
  await expect(run(true)).resolves.toMatchObject({projected:{receipt:{kind:'book',sidecarHash:hash}},slices:1})
})

test('Office references distinguish portable navigation from externally linked drawings', async () => {
  const page = 'https://publisher.invalid/edition?download=old.indd'
  const image = 'https://publisher.invalid/illustration.png'
  const header = (href: string) => '<d:image xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" x:href="'+href+'"/>'
  for (const href of [image,'//publisher.invalid/illustration.png'])
    await expect(run('odt',odt('','',header(href)))).rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part:'styles.xml'}})
  const part = 'word/_rels/header4.xml.rels'
  await expect(run('docx',docx(part,link(image).replace('/hyperlink"', '/image"'))))
    .rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part}})
  await expect(run('odt',odt('','','<t:a x:href="'+page+'">Publisher</t:a>'))).resolves.toMatchObject({originalPath:'House.odt'})
  await expect(run('docx',docx(part,link(page)))).resolves.toMatchObject({originalPath:'House.docx'})
})

test('Word header page-number fields retain the conventional formatting switch', async () => {
  const header = `<w:hdr xmlns:w="${word}"><w:p><w:fldSimple w:instr=" PAGE \\* MERGEFORMAT "/><w:r><w:instrText> NUMPAGES \\* MERGEFORMAT </w:instrText></w:r></w:p></w:hdr>`
  await expect(run('docx',docx('word/header1.xml',header))).resolves.toMatchObject({originalPath:'House.docx'})
})

test('SVG2 and Word VML drawings also require internal content', async () => {
  const svg = '<svg xmlns="http://www.w3.org/2000/svg"><image href="https://example.org/stamp.png"/></svg>'
  await expect(run('docx',docx('word/media/art.svg', svg))).rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part:'word/media/art.svg'}})
  const vml = '<v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:imagedata src="https://example.org/stamp.png"/></v:shape>'
  await expect(run('docx',docx('word/drawings/part.vml',vml))).rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part:'word/drawings/part.vml'}})
})

test('a relative Office drawing must identify a member inside the same package', async () => {
  for (const href of ['../outside.png','Pictures/missing.png','/Users/author/cover.png'])
    await expect(run('odt',odt('','',`<d:image xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" x:href="${href}"/>`)))
      .rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part:'styles.xml'}})
  const part = 'word/_rels/header1.xml.rels'
  const embedded = link('media/missing.png').replace('/hyperlink"', '/image"').replace(' TargetMode="External"','')
  await expect(run('docx',docx(part,embedded))).rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part}})
  const reference = zip([
    ['mimetype',enc.encode('application/vnd.oasis.opendocument.text')],
    ['styles.xml',enc.encode(`<s:header xmlns:s="${style}" xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:x="${xlink}"><d:image x:href="./Pictures/stamp.png"/></s:header>`)],
    ['Pictures/stamp.png',png],
  ])
  await expect(run('odt',reference)).resolves.toMatchObject({originalPath:'House.odt'})
})

test.each(['reference','output'] as const)('qualifies ODF linked content in the %s', async stage => {
  const drawings = 'urn:oasis:names:tc:opendocument:xmlns:drawing:1.0'
  const table = 'urn:oasis:names:tc:opendocument:xmlns:table:1.0'
  const packageWith = (content: string, members: [string, Uint8Array][] = []) => zip([
    ['mimetype',enc.encode('application/vnd.oasis.opendocument.text')],
    ['content.xml',enc.encode(`<o:document-content xmlns:o="${office}" xmlns:t="${text}" xmlns:d="${drawings}" xmlns:tbl="${table}" xmlns:x="${xlink}"><o:body><o:text>${content}</o:text></o:body></o:document-content>`)],
    ...members,
  ])
  async function inspect(bytes: Uint8Array) {
    if (stage === 'reference') return run('odt',bytes)
    exportAst.mockResolvedValueOnce({runtimeVersion:'3.9',mimeType:'application/vnd.oasis.opendocument.text',stderr:'',bytes})
    return run('odt',undefined,[],true)
  }
  for (const link of ['<t:section t:name="Borrowed"><t:section-source x:href="../adjacent.odt"/></t:section>',
    '<tbl:table-source x:href="adjacent.ods"/>','<d:object x:href="MissingFormula/"/>',
    '<t:dde-connection-decls><t:dde-connection-decl t:name="Fixture" o:dde-application="Inert" o:dde-topic="Example" o:dde-item="Label"/></t:dde-connection-decls>']) {
    await expect(inspect(packageWith(link))).rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part:'content.xml'}})
  }
  await expect(inspect(packageWith('<d:image x:href="%2FPictures/own.png"/>',[['Pictures/own.png',png]])))
    .rejects.toMatchObject({diagnostic:{code:'composition-unsafe-link',part:'content.xml'}})
  const controls = '<t:a x:href="#term">Term</t:a><t:a x:href="https://press.invalid/">Publisher</t:a>' +
    '<d:image x:href="Pictures/own.png"/><d:object x:href="Formula-0/"/>'
  await expect(inspect(packageWith(controls,[['Pictures/own.png',png],
    ['Formula-0/content.xml',enc.encode('<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>')]]))).resolves.toBeDefined()
})

test.each([
  {exit:'return',rejectWriter:false}, {exit:'return',rejectWriter:true},
  {exit:'throw',rejectWriter:false}, {exit:'throw',rejectWriter:true},
])('drains a started writer on callback $exit and writer rejection $rejectWriter', async ({exit,rejectWriter}) => {
  const ledger = createRuntimeBudget(1_000_000)
  const writerFailure = Error('Writer failure'), callbackFailure = Error('Callback failure')
  let resume!: () => void, entered!: () => void
  const pending = new Promise<void>(resolve => { resume = resolve })
  const started = new Promise<void>(resolve => { entered = resolve })
  const deferredPort: PandocAstPort = {...port, async exportAst() {
    entered()
    await pending
    if (rejectWriter) throw writerFailure
    return {runtimeVersion:'3.9',mimeType:'text/markdown',bytes:Uint8Array.of(65),stderr:''}
  }}
  let completed = false, builtReceipt = false, handoffs = 0
  const operation = projection.withPreparedWriter({format:'markdown'},deferredPort,{
    budget,accounting:ledger,retainArtifact(lease) { handoffs++; lease.release() },
  },
    async () => ({ast:document(),metadata:{},paragraphs:[],capabilities:[],resourceCount:0,resolveFiles:async () => emptyFiles()}),
    async ready => {
      // Deliberately discard the promise; the writer scope still owns its I/O.
      void ready.write(() => {builtReceipt = true;return {receipt:'book',diagnostics:[]}})
      if (exit === 'throw') throw callbackFailure
      return 'callback result'
    }).then(value => value, error => error).finally(() => {completed = true})
  await started
  await new Promise<void>(resolve => setTimeout(resolve, 0))
  const before = {completed,bytes:ledger.ownedBytes}
  resume()
  const result = await operation
  await new Promise<void>(resolve => setTimeout(resolve, 0))
  expect(before.completed).toBe(false)
  expect(before.bytes).toBeGreaterThan(0)
  expect(result).toBe(exit === 'throw' ? callbackFailure : rejectWriter ? writerFailure : 'callback result')
  expect(builtReceipt).toBe(!rejectWriter)
  expect(handoffs).toBe(exit === 'return' && !rejectWriter ? 1 : 0)
  expect(ledger.ownedBytes).toBe(0)
})

test.each(['check','write'] as const)('cancellation at callback return prevents %s handoff', async phase => {
  const ledger = createRuntimeBudget(1_000_000), stop = new AbortController()
  let handoffs = 0
  const oneByte: PandocAstPort = {...port, async exportAst() {
    return {runtimeVersion:'3.9', mimeType:'text/markdown', bytes:Uint8Array.of(65), stderr:''}
  }}
  const result = projection.withPreparedWriter({format:'markdown'},oneByte,{
    budget, signal:stop.signal, accounting:ledger, retainArtifact(lease) { handoffs++; lease.release() },
  }, async () => ({ast:document(), metadata:{}, paragraphs:[], capabilities:[], resourceCount:0, resolveFiles:async () => emptyFiles()}),
  async ready => {
    const value = phase === 'write' ? await ready.write(() => ({receipt:'book',diagnostics:[]})) : 'checked'
    stop.abort()
    return value
  })
  await expect(result).rejects.toMatchObject({name:'AbortError'})
  expect(handoffs).toBe(0)
  expect(ledger.ownedBytes).toBe(0)
})
