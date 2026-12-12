import type { ComposedOffice } from './composed-office.js'
import type { DerivativeFiles } from './projection-images.js'
import type { ProjectedMedia, VerifiedWriterFiles } from './projection.js'
import type { RuntimeAccounting, RuntimeLease } from './runtime-accounting.js'
import { markupBytes, utf8Length } from './pandoc/budget.js'
import { parseXml } from './docx/xml.js'
import { checkStyleRelationships, effectsPath, mainRelationships, readContentTypes, rootRelationships, stylePartTypes, stylesPath } from './docx/opc.js'
import { readReferenceStyles, reserveReferenceBookmarks, WordStylePlan, type DocxReference } from './docx/styles.js'
import { SaxesParser, type SaxesTagNS } from 'saxes'
import { zipIndex, type SourceFile } from './assembly/zip-index.js'
import { fixedByteView } from './wasm/bytes.js'
import { isContract, type Output } from './generated/contracts.js'
import type { ResourceHost, ResourceRequest } from './resource-host.js'
import type { PandocAstBudget, PandocAstFormat, PandocDocument } from './pandoc/types.js'
import { failure, PandocError } from './pandoc/error.js'
import { markdownNoteIndent, prepareMarkdownInlines, protectMarkdownAmpersands } from './pandoc/markdown-notes.js'
import capabilities from './pandoc/writer-policy.json' with { type: 'json' }

const encode = new TextEncoder()
const arrayBufferLength = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength')!.get!
const invalid = (message: string) => failure('invalid_contract', 'pandoc.resources', message)
const limit = () => failure('limit_exceeded', 'pandoc.resources', 'Projection file budget exceeded')
const unsupported = (message: string) => failure('unsupported_rule', 'pandoc.export', message)
import { sha256 as digest } from './sha256.js'
export async function sha256(bytes: Uint8Array<ArrayBuffer>, accounting?: RuntimeAccounting) {
  const hold = accounting?.reserve({ 'SHA-256 input snapshot': bytes.byteLength })
  try { return await digest(bytes) } finally { hold?.release() }
}
const extensions: Record<string, string> = { 'image/png': 'png', 'image/jpeg': 'jpg', 'image/gif': 'gif', 'image/webp': 'webp' }
function requireEqualBytes(bytes: ArrayLike<number> | null, existing: Uint8Array, path: string) {
  if (bytes === existing) return
  if (!bytes || bytes.length !== existing.length || existing.some((v, index) => v !== bytes[index])) {
    throw failure('asset_integrity', 'pandoc.resources', 'Conflicting bytes for shared writer image', path)
  }
}

export async function readManifest(host: ResourceHost, request: ResourceRequest, signal: AbortSignal, owner?: RuntimeLease, existing?: Uint8Array<ArrayBuffer>) {
  const supply = await host.read(Object.freeze(request), signal)
  if (!supply || typeof supply !== 'object') throw invalid('Expected a resource reply')
  try {
    signal.throwIfAborted()
    if (supply.jobId !== request.jobId || supply.sessionId !== request.sessionId || supply.generation !== request.generation ||
      supply.resourceId !== request.resourceId || supply.maxBytes !== request.maxBytes || supply.purpose !== 'image') {
      throw invalid('Resource reply belongs to another request')
    }
    if (supply.status !== 'ok') {
      if (!['missing', 'ambiguous', 'limit', 'cancelled'].includes(supply.status) || !isContract('Diagnostic', supply.diagnostic))
        throw invalid('Expected a defined resource refusal and diagnostic')
      throw supply.diagnostic
    }
    const bytes = fixedByteView(supply.bytes)
    const length = bytes?.byteLength
    if (!bytes || length === undefined || length !== supply.byteLength || supply.ownership !== 'transfer' ||
      bytes.byteOffset !== 0 || bytes.buffer.byteLength !== length || arrayBufferLength.call(bytes.buffer) !== length ||
      typeof supply.release !== 'function') throw invalid('Expected an exact owned media lease')
    if (length > request.maxBytes) throw limit()
    if (existing) {
      requireEqualBytes(bytes, existing, request.resourceId)
      return existing
    }
    owner?.grow('writer media snapshot', length)
    return new Uint8Array(bytes)
  } finally { if (supply.status === 'ok' && typeof supply.release === 'function') supply.release() }
}

export async function projectionFiles(resources: Output.ProjectionResource[], host: ResourceHost, generation: number,
  format: PandocAstFormat, remaining: number, slots: number, signal: AbortSignal, owner?: RuntimeLease, accounting?: RuntimeAccounting, placementOwner = owner, derivatives?: DerivativeFiles,
  shared?: Map<string, Uint8Array<ArrayBuffer>>, localBudget?: {maxBytes:number;maxFiles:number}): Promise<VerifiedWriterFiles> {
  const sessionId = crypto.randomUUID()
  const media: ProjectedMedia[] = []
  const files: Record<string, Uint8Array<ArrayBuffer>> = Object.create(null)
  const paths = new Map<string, string>(), identities = new Map<string, string>()
  const content = new Map<string, { hash: string; mediaType: string }>()
  let localBytes = localBudget?.maxBytes ?? remaining
  let localFiles = localBudget?.maxFiles ?? slots
  for (const r of resources) {
    signal.throwIfAborted()
    placementOwner?.grow('projection placement and indexes', 512 + 4 * ((r.path?.length ?? 0) + (r.originalReference?.length ?? 0) + String(r.origin?.id ?? '').length))
    const { bytes, ...description } = r
    const item: ProjectedMedia = {
      ...description, originalPath: r.originalReference ?? r.path,
      filename: null, location: null, locations: [], byteLength: 0, disposition: 'placeholder'
    }
    media.push(item)
    if (r.placeholder) continue
    const { path, sha256: hash, mediaType, origin } = r
    if (!origin || !path || !hash || !/^[a-f0-9]{64}$/.test(hash) || !mediaType || !Object.hasOwn(extensions, mediaType)) throw invalid('Incomplete qualified media identity')
    placementOwner?.grow('encoded media identity', 12 * String(origin.id).length + 128)
    const identity = JSON.stringify([origin.kind, origin.id])
    // Embedded nodes have individual source identities but share a content-addressed native path.
    const stableIdentity = origin.kind === 'embedded' ? JSON.stringify(['embedded', hash]) : identity
    let id: string
    if (origin.kind === 'manifest' && /^[A-Za-z0-9_-]{1,128}$/.test(origin.id)) id = origin.id
    else {
      const wire = accounting?.reserve({ 'media identity UTF-8': utf8Length(stableIdentity) })
      try { id = await sha256(encode.encode(stableIdentity), accounting) } finally { wire?.release() }
    }
    const pathFile = paths.get(path), originFile = identities.get(identity)
    const derived = r.derivation
    const png = derived && derivatives?.get(derived.index)
    if (derived && (!png || bytes || derived.outputSha256 !== hash || derived.outputByteLength !== png.length ||
        derived.outputMediaType !== mediaType || mediaType !== 'image/png'))
      throw invalid('Writer derivative differs from native media identity')
    const filename = shared ? 'r-' + hash + '.' + extensions[mediaType] : pathFile ?? originFile ?? (derived ? 'r-derivative.' + derived.index + '.' + derived.sourceSha256 + '.png'
      : 'r-' + id + '.' + extensions[mediaType])
    const registered = content.get(filename)
    if ((shared && ((pathFile && pathFile !== filename) || (originFile && originFile !== filename))) ||
        (pathFile && originFile && pathFile !== originFile) ||
        (registered && (registered.hash !== hash || registered.mediaType !== mediaType || (!shared && !pathFile && !originFile)))) {
      throw invalid('Conflicting qualified media identity')
    }
    paths.set(path, filename)
    identities.set(identity, filename)
    content.set(filename, {hash, mediaType})
    item.filename = filename
    item.disposition = format === 'markdown' ? 'linked' : 'embedded'
    if (format === 'markdown') {
      item.location = filename
      item.locations = [filename]
    }
    if (localBudget && !registered && localFiles-- <= 0) throw limit()
    const existing = files[filename] ?? shared?.get(filename)
    if (existing) {
      if (localBudget && !registered && (localBytes -= existing.length) < 0) throw limit()
      if (png) requireEqualBytes(png, existing, path)
      else if (origin.kind !== 'manifest') requireEqualBytes(bytes, existing, path)
      else if (!originFile) {
        await readManifest(host, {resourceId:origin.id, purpose:'image', maxBytes:existing.length, sessionId,
          generation, jobId:media.length}, signal, owner, existing)
      }
      item.byteLength = existing.length
      continue
    }
    if (slots-- <= 0 || remaining <= 0) throw limit()
    const available = localBudget ? Math.min(remaining, localBytes) : remaining
    let owned: Uint8Array<ArrayBuffer>
    if (png) {
      if (png.length > available) throw limit()
      owned = png
    } else if (origin.kind === 'manifest') {
      owned = await readManifest(host, { resourceId: origin.id, purpose: 'image', maxBytes: available, sessionId, generation, jobId: media.length }, signal, owner)
    } else {
      if (!bytes || bytes.length > available) throw limit()
      const length = bytes.length
      owner?.grow('writer media snapshot', length)
      owned = new Uint8Array(length)
      for (let i = 0; i < length; i++) owned[i] = bytes[i]
    }
    if (await sha256(owned, accounting) !== hash) throw failure('asset_integrity', 'pandoc.resources', 'Writer media differs from native qualification', path)
    item.byteLength = owned.length
    remaining -= owned.length
    localBytes -= owned.length
    files[filename] = owned
    shared?.set(filename, owned)
  }
  return { files, paths, media }
}

// The writer's private files stay flat. Only the owned AST targets and the
// published sidecar destinations use this path. Both URI segments are already safe.
export function rebaseMarkdownSidecars(directory: 'media', files: Record<string, Uint8Array<ArrayBuffer>>,
  paths: Map<string, string>, media: ProjectedMedia[], publication?: RuntimeLease, accounting?: RuntimeAccounting) {
  const sidecars = Object.entries(files)
  if (!sidecars.length) return sidecars
  const index = accounting?.reserve({ 'Markdown destination index': 128 })
  try {
    const destinations = new Map<string, string>()
    for (const sidecar of sidecars) {
      const basename = sidecar[0]
      index?.grow('Markdown destination index entry', 128)
      publication?.grow('Markdown sidecar path and file entry', 128 + 2 * (directory.length + 1 + basename.length))
      const destination = directory + '/' + basename
      destinations.set(basename, destination)
      sidecar[0] = destination
    }
    for (const [path, basename] of paths) paths.set(path, destinations.get(basename)!)
    for (const item of media) {
      if (item.filename === null) continue
      const destination = destinations.get(item.filename)!
      item.filename = item.location = item.locations[0] = destination
    }
    return sidecars
  } finally { index?.release() }
}

type Node = { t: string; c: unknown[] }
type Attr = [string, string[], [string, string][]]
type Citation = { citationPrefix: unknown[]; citationSuffix: unknown[]; citationMode: { t: string } }
const citationAffixes = ['citationPrefix', 'citationSuffix'] as const
// This pass consumes the validated, owned final Pandoc AST. It has no IDML input.
export function prepareWriterDocument(ast: PandocDocument, paths: Map<string, string>, format: PandocAstFormat, owner?: RuntimeLease,
  wordStyles = format === 'docx' ? new WordStylePlan() : undefined, composed = false) {
  const styles = new Map<string, string>()
  const used = new Set<string>()
  const office = format === 'odt' || format === 'docx'
  function visit(value: unknown, characterStyle: boolean, markdown?: 'normal' | 'raised', noteScope?: 'body' | 'indented', inDocxNote = false): boolean {
    if (value === null || typeof value !== 'object') return false
    const node = value as Node
    if (composed && (node.t === 'RawInline' || node.t === 'RawBlock'))
      throw failure('composition-raw-content', 'pandoc.export', 'Raw pass-through content cannot be composed')
    const indented = markdown && noteScope && (node.t === 'Para' || node.t === 'Plain') &&
      markdownNoteIndent(node.c, 'detect') === 'indent'
    if (markdown && noteScope === 'indented' && node.t === 'Str') {
      const inline = value as { c: string }
      inline.c = protectMarkdownAmpersands(inline.c, owner)
    }
    if (markdown && node.t === 'Cite' && (node.c[0] as Citation[]).length) {
      // The Markdown writer emits the records, discarding the rendered
      // inlines and the first AuthorInText record's prefix.
      if (visit(node.c[1], false)) throw unsupported('Markdown discards notes in rendered citation text')
      const records = node.c[0] as Citation[]
      let hasNote = false
      for (const record of records) {
        for (const key of citationAffixes) {
          const ignored = record === records[0] && key === 'citationPrefix' && record.citationMode.t === 'AuthorInText'
          if (visit(record[key], false, ignored ? undefined : markdown, noteScope)) {
            if (ignored) throw unsupported('Markdown discards notes in the prefix of an in-text author citation')
            if (markdown === 'raised') throw unsupported('Markdown cannot preserve notes within a superscripted citation')
            hasNote = true
          }
          if (!ignored) record[key] = prepareMarkdownInlines(record[key], owner)
        }
      }
      return hasNote
    }
    if (node.t === 'Image') {
      const target = node.c[2] as [string, string]
      const path = target[0], filename = paths.get(path)
      if (!filename) throw invalid('Image has no qualified native resource: ' + path)
      used.add(path)
      target[0] = filename
    }
    if (characterStyle && (['Code', 'Link', 'Math', 'Image', 'Note'].includes(node.t) ||
      (node.t === 'Span' && (node.c[0] as Attr)[1].length > 0))) {
      throw unsupported('Custom character style conflicts with nested functional Office style')
    }
    if (office && ['Header', 'Div', 'Span', 'CodeBlock', 'Table', 'Figure', 'Link', 'Code'].includes(node.t)) {
      const attr = node.c[node.t === 'Header' ? 1 : 0] as Attr
      if (attr[1].length) {
        if (node.t !== 'Div' && node.t !== 'Span') throw unsupported('Custom role conflicts with functional Office style on ' + node.t)
        const paragraph = node.t === 'Div'
        if (owner) {
          const units = attr[1].reduce((sum, role) => sum + role.length + 1, 0)
          owner.grow('encoded Office style name and attributes', 256 + 24 * units)
        }
        const name = (paragraph ? capabilities.officeRoles.paragraphPrefix : capabilities.officeRoles.characterPrefix) +
          attr[1].map(role => encodeURIComponent(role).replace(/[!'()*]/g, c => '%' + c.charCodeAt(0).toString(16))).join('+')
        if (attr[2].some(([k]) => k === 'custom-style')) throw unsupported('Conflicting custom-style attribute')
        if (paragraph) {
          const children = node.c[1] as Node[]
          if (children.length === 1 && children[0].t === 'BlockQuote') node.c[1] = children[0].c
          if (!(node.c[1] as Node[]).every(child => child.t === 'Para' || child.t === 'Plain')) throw unsupported('Office paragraph role needs paragraph contents')
        }
        if (!paragraph) characterStyle = true
        // Unbound note paragraphs inherit the native Word note style.
        const primary = wordStyles ? wordStyles.writerName(paragraph ? 'paragraph' : 'character', attr[1], name, inDocxNote) : name
        if (primary !== undefined) {
          attr[2].push(['custom-style', primary])
          if (format === 'odt') styles.set(name, paragraph ? 'paragraph' : 'text')
        }
      }
    }
    const fields = value as Record<string, unknown>
    let hasNote = node.t === 'Note'
    let childMarkdown = markdown
    const childNoteScope = hasNote ? 'body' : indented ? 'indented' : noteScope
    if (markdown && node.t === 'Superscript') childMarkdown = 'raised'
    if (markdown && hasNote) childMarkdown = 'normal'
    for (const key in fields) {
      if (!Object.hasOwn(fields, key)) continue
      const child = fields[key]
      if (visit(child, characterStyle, childMarkdown, childNoteScope, inDocxNote || (format === 'docx' && node.t === 'Note'))) hasNote = true
      if (markdown && Array.isArray(child)) {
        if (indented && key === 'c') markdownNoteIndent(child, 'spell', owner)
        const runs = prepareMarkdownInlines(child, owner)
        if (runs !== child) fields[key] = runs
      }
    }
    return hasNote
  }
  visit(ast, false, format === 'markdown' ? 'normal' : undefined)
  if (used.size !== paths.size) throw invalid('Qualified resource absent from final Pandoc image nodes')
  return styles
}

const styleNs = 'urn:oasis:names:tc:opendocument:xmlns:style:1.0'
const textNs = 'urn:oasis:names:tc:opendocument:xmlns:text:1.0'
function attribute(node: SaxesTagNS, uri: string, local: string) {
  return Object.values(node.attributes).find(a => a.uri === uri && a.local === local)?.value
}

function readXml(bytes: Uint8Array, budget: PandocAstBudget, open: (node: SaxesTagNS) => void,
  close?: (node: SaxesTagNS) => void, xhtml = false, text?: (value: string) => void) {
  const parser = new SaxesParser({ xmlns: true })
  let depth = 0, nodes = 0
  parser.on('doctype', value => {
    if (!xhtml || value.trim() !== 'html') throw invalid('Unexpected package XML doctype')
  })
  parser.on('opentag', node => {
    if (++depth > budget.maxDepth || ++nodes > budget.maxNodes) throw limit()
    open(node)
  })
  parser.on('closetag', node => { depth--; close?.(node) })
  if (text) {
    parser.on('text', text)
    parser.on('cdata', text)
  }
  parser.write(new TextDecoder('utf-8', { fatal: true }).decode(bytes)).close()
}

/** Validate the actual expanded reference once before Pandoc receives the original ZIP bytes. */
export async function verifyReference(bytes: Uint8Array<ArrayBuffer>, format: PandocAstFormat, budget: PandocAstBudget,
  signal: AbortSignal, name: string, accounting?: RuntimeAccounting, referenceOwner?: RuntimeLease, composition?: ComposedOffice) {
  const refs: DocxReference | undefined = format === 'docx' ? { paragraphs: new Map(), bookmarks: new Set() } : undefined
  let remaining = budget.maxInputBytes
  const members = new Set<string>()
  const files: SourceFile[] = []
  let manifest: SourceFile | undefined
  let matchesFormat = false
  const archive = accounting?.reserve({ 'reference Blob': bytes.length })
  try {
    for await (const entry of zipIndex(new Blob([bytes]), { maxPackageBytes: budget.maxInputBytes }, budget.maxInputBytes, n => archive?.grow('retained reference ZIP directory', 8 * n), signal, accounting)) {
      if (members.size >= budget.maxNodes) throw limit()
      if (members.has(entry.sourcePath)) throw invalid('Duplicate reference member')
      archive?.grow('reference package member and extraction handle', 256 + 2 * entry.sourcePath.length)
      members.add(entry.sourcePath)
      if (entry.directory) continue
      if (entry.file.size > remaining) throw limit()
      remaining -= entry.file.size
      if (refs && entry.sourcePath === '[Content_Types].xml') manifest = entry.file
      else files.push(entry.file)
    }
    // A source handle borrows compressed bytes from the indexed Blob. Read
    // the manifest first even when the ZIP puts it after a reference header.
    let types: ReturnType<typeof readContentTypes> | undefined
    if (manifest) {
      const working = accounting?.reserve({ 'reference expanded manifest': manifest.size })
      try {
        const data = await manifest.read(signal)
        const part = parseXml(manifest.sourcePath, data, budget, working)
        composition?.inspect(part)
        types = readContentTypes(part, archive)
      } finally { working?.release() }
    }
    const styleTypes = types && stylePartTypes(types, members)
    for (const file of files) {
      const working = accounting?.reserve({ 'reference expanded entry': file.size })
      try {
        const data = await file.read(signal)
        const inspected = composition?.inspectPart(file.sourcePath) ? parseXml(file.sourcePath, data, budget, working) : undefined
        if (inspected) composition!.inspect(inspected)
        if (format === 'odt' && file.sourcePath === 'mimetype') {
          working?.grow('reference decoded MIME', 4 * data.length)
          matchesFormat = new TextDecoder().decode(data) === 'application/vnd.oasis.opendocument.text'
        } else if (refs && (file.sourcePath === rootRelationships || file.sourcePath === mainRelationships)) {
          checkStyleRelationships(inspected ?? parseXml(file.sourcePath, data, budget, working), path => members.has(path), styleTypes, working)
        } else if (refs && (file.sourcePath === stylesPath || file.sourcePath === effectsPath)) {
          readReferenceStyles(inspected ?? parseXml(file.sourcePath, data, budget, working), refs, referenceOwner)
        } else if (refs && types?.isStory(file.sourcePath)) {
          reserveReferenceBookmarks(inspected ?? parseXml(file.sourcePath, data, budget, working), refs, referenceOwner)
          if (types.isDocument(file.sourcePath)) matchesFormat = true
        }
      } finally { working?.release() }
    }
    composition?.finish(members)
    if (!matchesFormat) throw invalid('Reference document has a different package format')
    return refs
  } catch (error) {
    signal.throwIfAborted()
    if (error instanceof PandocError && error.diagnostic.code.startsWith('composition-')) throw error
    const e = error as { code?: string; diagnostic?: { code: string } }
    const code = e?.code === 'limit_exceeded' || e?.diagnostic?.code === 'limit_exceeded' ? 'limit_exceeded' : 'invalid_contract'
    if (error instanceof PandocError && error.diagnostic.part &&
        [stylesPath, effectsPath, rootRelationships, mainRelationships, '[Content_Types].xml'].includes(error.diagnostic.part))
      throw failure(code, 'pandoc.resources', error.message, error.diagnostic.part)
    throw failure(code, 'pandoc.resources', 'Invalid or over-budget ' + format.toUpperCase() + ' reference package', name)
  } finally { archive?.release() }
}

function inspectOdtStyles(expected: Map<string, string>, budget: PandocAstBudget, index?: RuntimeLease) {
  const definitions = new Set<string>(), uses = new Set<string>()
  function retain(set: Set<string>, name: string) {
    if (set.has(name)) return
    index?.grow('verified ODT style identity', 128 + 2 * name.length)
    set.add(name)
  }
  return {
    inspect(bytes: Uint8Array, definition: boolean) {
      readXml(bytes, budget, node => {
        if (definition && node.uri === styleNs && node.local === 'style') {
          const name = attribute(node, styleNs, 'name'), family = attribute(node, styleNs, 'family')
          if (name && expected.has(name) && expected.get(name) === family) retain(definitions, name)
        } else if (!definition && node.uri === textNs) {
          const name = attribute(node, textNs, 'style-name')
          const family = node.local === 'span' ? 'text' : ['p', 'h'].includes(node.local) ? 'paragraph' : null
          if (name && expected.get(name) === family) retain(uses, name)
        }
      })
    },
    verify() {
      for (const name of expected.keys()) if (!definitions.has(name) || !uses.has(name))
        throw unsupported('ODT requires an associated reference style of the correct family: ' + name)
    }
  }
}

function packagePath(part: string, target: string) {
  const url = new URL(target, 'https://package.invalid/' + part)
  return url.origin === 'https://package.invalid' ? decodeURIComponent(url.pathname.slice(1)) : null
}

// Only values in the format's actual metadata vocabulary and property part qualify.
function retainedProperties(data: Uint8Array, part: string, requested: ReadonlyMap<string, string>, budget: PandocAstBudget) {
  const retained = new Set<string>()
  const dc = 'http://purl.org/dc/elements/1.1/'
  const odfMeta = 'urn:oasis:names:tc:opendocument:xmlns:meta:1.0'
  const parents: SaxesTagNS[] = []
  let capture: {key: string; depth: number; value: string} | undefined
  readXml(data, budget, node => {
    const parent = parents.at(-1)
    parents.push(node)
    // Nested markup does not represent the requested literal scalar.
    capture = undefined
    const standard = (part === 'docProps/core.xml' && parent?.uri === 'http://schemas.openxmlformats.org/package/2006/metadata/core-properties' && parent.local === 'coreProperties') ||
      (part === 'meta.xml' && parent?.uri === 'urn:oasis:names:tc:opendocument:xmlns:office:1.0' && parent.local === 'meta') ||
      (part.endsWith('.opf') && parent?.uri === 'http://www.idpf.org/2007/opf' && parent.local === 'metadata')
    let key: string | undefined
    if (standard && node.uri === dc) {
      if (node.local === 'title') key = 'title'
      if (node.local === 'language') key = 'lang'
    } else {
      if (part === 'meta.xml' && standard && node.uri === odfMeta && node.local === 'user-defined' && attribute(node, odfMeta, 'value-type') === 'string') {
        key = attribute(node, odfMeta, 'name')
      } else if (part === 'docProps/custom.xml' && parent?.uri === 'http://schemas.openxmlformats.org/officeDocument/2006/custom-properties' &&
        parent.local === 'property' && node.uri === 'http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes' && node.local === 'lpwstr') {
        key = attribute(parent, '', 'name')
      }
      if (key === 'title' || key === 'lang') return
    }
    if (key && requested.has(key)) capture = {key, depth: parents.length, value: ''}
  }, () => {
    if (capture?.depth === parents.length) {
      if (capture.value === requested.get(capture.key)) retained.add(capture.key)
      capture = undefined
    }
    parents.pop()
  }, false, text => { if (capture) capture.value += text })
  return retained
}

// Verify actual output locations against qualified bytes, including writer-renamed assets.
export async function verifyPackage(bytes: Uint8Array<ArrayBuffer>, format: PandocAstFormat, media: ProjectedMedia[],
  styles: Map<string, string>, budget: PandocAstBudget, signal: AbortSignal, metadata: ReadonlyMap<string, string> = new Map(), accounting?: RuntimeAccounting, resultOwner?: RuntimeLease, wordStyles?: WordStylePlan, composition?: ComposedOffice) {
  if (format === 'markdown') return
  const archive = accounting?.reserve({ 'writer verification Blob': bytes.length })
  let office: ReturnType<typeof inspectOdtStyles> | undefined
  try {
    if (format === 'odt' && styles.size) office = inspectOdtStyles(styles, budget, archive)
    const embedded = new Map<string, string>()
    const referenced: string[] = []
    const documentImages: {part: string; path: string}[] = []
    const relationships = new Map<string, string>()
    const blips: string[] = []
    const expected = new Set(media.filter(m => m.filename).map(m => m.sha256))
    const seen = new Set<string>()
    const properties = new Map<string, Set<string>>()
    let opf: string | undefined
    let remaining = budget.maxOutputBytes, count = 0
    for await (const entry of zipIndex(new Blob([bytes]), { maxPackageBytes: budget.maxOutputBytes }, budget.maxOutputBytes, n => archive?.grow('writer ZIP index', n), signal, accounting)) {
      if (++count > budget.maxNodes) throw limit()
      if (entry.directory) continue
      const name = entry.sourcePath
      if (seen.has(name)) throw invalid('Duplicate file in writer package: ' + name)
      archive?.grow('writer package member', 128 + 2 * name.length)
      seen.add(name)
      const inspectPart = composition?.inspectPart(name)
      const stylePart = name === 'styles.xml'
      const contentPart = name === 'content.xml'
      const wordStylePart = !!wordStyles?.byId.size && ['word/styles.xml','word/document.xml','word/footnotes.xml'].includes(name)
      const image = expected.size > 0 && (format === 'docx' ? name.startsWith('word/media/') : format === 'odt' ?
        name.startsWith('Pictures/') : /^EPUB\/media\//.test(name))
      const wordRelations = format === 'docx' && /^word\/_rels\/.+\.xml\.rels$/.test(name)
      const xhtml = format === 'epub' && name.startsWith('EPUB/') && name.endsWith('.xhtml')
      // Headers and footers from an Office reference can repeat a logo independently of the book's native placements.
      const bookContent = name === 'content.xml' || /^word\/(document|footnotes|endnotes)\.xml$/.test(name)
      const imageMarkup = xhtml || (expected.size > 0 && (wordRelations || bookContent))
      const metadataPart = metadata.size > 0 && (format === 'docx' ? ['docProps/core.xml', 'docProps/custom.xml'].includes(name) :
        format === 'odt' ? name === 'meta.xml' : name === 'META-INF/container.xml' || name.endsWith('.opf'))
      if (!inspectPart && !image && !imageMarkup && !metadataPart && !wordStylePart && !(office && (stylePart || contentPart))) continue
      if (entry.file.size > remaining) throw limit()
      remaining -= entry.file.size
      const working = accounting?.reserve({ 'expanded writer entry': entry.file.size })
      try {
        const data = await entry.file.read(signal)
        const inspected = inspectPart ? parseXml(name, data, budget, working) : undefined
        if (inspected) composition!.inspect(inspected)
        if (!image) working?.grow('writer XML parsing', markupBytes(data))
        if (metadataPart) {
          if (name === 'META-INF/container.xml') {
            readXml(data, budget, node => {
              if (!opf && node.uri === 'urn:oasis:names:tc:opendocument:xmlns:container' && node.local === 'rootfile' &&
                attribute(node, '', 'media-type') === 'application/oebps-package+xml') opf = attribute(node, '', 'full-path')
            })
          } else properties.set(name, retainedProperties(data, name, metadata, budget))
        }
        if (image) {
          archive?.grow('verified embedded image', 256)
          embedded.set(name, await sha256(data, accounting))
          continue
        }
        if (wordStylePart) wordStyles!.inspectFinal(inspected ?? parseXml(name,data,budget))
        if (office && (stylePart || contentPart)) office.inspect(data, stylePart)
        if (imageMarkup) readXml(data, budget, node => {
          if (wordRelations && node.uri === 'http://schemas.openxmlformats.org/package/2006/relationships' && node.local === 'Relationship') {
            const part = name.replace('/_rels/', '/').slice(0, -5)
            const target = attribute(node, '', 'Target'), id = attribute(node, '', 'Id')
            if (target && id && attribute(node, '', 'Type')?.endsWith('/image') && attribute(node, '', 'TargetMode') !== 'External') {
              archive?.grow('writer image relationship', 256 + 16 * (name.length + target.length + id.length))
              const path = packagePath(part, target)
              if (path) relationships.set(part + '\0' + id, path)
            }
          } else if (format === 'docx' && node.uri === 'http://schemas.openxmlformats.org/drawingml/2006/main' && node.local === 'blip') {
            const id = attribute(node, 'http://schemas.openxmlformats.org/officeDocument/2006/relationships', 'embed')
            if (id) {
              archive?.grow('writer drawing reference', 128 + 2 * (name.length + id.length))
              blips.push(name + '\0' + id)
            }
          } else {
            const odt = format === 'odt' && node.uri === 'urn:oasis:names:tc:opendocument:xmlns:drawing:1.0' && node.local === 'image'
            const epub = xhtml && node.uri === 'http://www.w3.org/1999/xhtml' && node.local === 'img'
            const href = odt ? attribute(node, 'http://www.w3.org/1999/xlink', 'href') : epub ? attribute(node, '', 'src') : null
            if (href) archive?.grow('writer image path', 256 + 16 * (name.length + href.length))
            const path = href && packagePath(name, href)
            if (path && epub) documentImages.push({part: name, path})
            else if (path) referenced.push(path)
          }
        }, undefined, xhtml)
      } finally { working?.release() }
    }
    for (const {part, path} of documentImages) {
      if (!seen.has(path)) {
        const placement = media.filter(item => item.filename)
        const source = placement.length === 1 ? placement[0].originalPath : part
        throw failure('conversion_failed', 'pandoc.export', 'Unresolved image in ' + part + ': ' + path, source ?? part)
      }
      // Pandoc repeats heading images in its navigation document independently of body placements.
      if (part.startsWith('EPUB/text/') && part !== 'EPUB/text/title_page.xhtml') referenced.push(path)
    }
    for (const key of blips) {
      const path = relationships.get(key)
      if (path) referenced.push(path)
    }
    const uses = new Map<string, { count: number; paths: Set<string> }>()
    for (const path of referenced) {
      const hash = embedded.get(path)
      if (!hash) continue
      const group = uses.get(hash) ?? {count: 0, paths: new Set<string>()}
      group.count++
      group.paths.add(path)
      uses.set(hash, group)
    }
    composition?.finish(seen)
    office?.verify()
    wordStyles?.verify()
    for (const key of metadata.keys()) {
      const part = format === 'docx' ? (key === 'title' || key === 'lang' ? 'docProps/core.xml' : 'docProps/custom.xml') :
        format === 'odt' ? 'meta.xml' : opf
      if (!part || !properties.get(part)?.has(key)) throw unsupported('Writer did not preserve requested metadata value: ' + key)
    }
    const locations = new Map<string, string[]>()
    for (const item of media) {
      if (!item.filename) continue
      const hash = item.sha256!, group = uses.get(hash)
      if (!group || !group.count) throw failure('conversion_failed', 'pandoc.export', 'Missing writer drawing for qualified image placement', item.originalPath)
      group.count--
      if (!locations.has(hash) && resultOwner) {
        resultOwner.grow('verified image location list', 64 + 8 * group.paths.size)
        for (const path of group.paths) resultOwner.grow('verified image location string', 64 + 2 * path.length)
      }
      const paths = locations.get(hash) ?? [...group.paths]
      locations.set(hash, paths)
      item.locations = paths
      item.location = paths.length === 1 ? paths[0] : null
    }
  } finally { archive?.release() }
}
