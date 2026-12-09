import { failure } from '../pandoc/error.js'
import type { PandocDocument } from '../pandoc/types.js'
import type { RuntimeLease } from '../runtime-accounting.js'
import { checkFootnoteRelationship, readContentTypes } from './opc.js'
import { idLengthMessage, wordStyleLimit } from './word-compatibility.js'
import { privateBookmarkName, type DocxReference } from './styles.js'
import type { DocxParts } from './package.js'
import { applyXmlEdits, attribute, invalidDocx, isElement, type XmlEdit, type XmlElement, type XmlPart } from './xml.js'

type AstNode = { t: string; c: unknown[] }
interface Paragraphs { styles: string[]; complete: boolean; wrapped: boolean }
export interface NotePlan { nativeParagraph: string; nativeMarker: string; count: number; bookmarks: Map<string, Paragraphs>; directCounts: Map<number, number> }

// Record the expected native paragraph style IDs independently of Word's
// numbering and traversal order. Structural later blocks keep their own writer
// semantics; only the contiguous authored paragraph prefix is counted there.
function paragraphPrefix(note: AstNode, nativeParagraph: string, refs?: ReadonlyMap<string, string | null>, owner?: RuntimeLease): Paragraphs {
  const styles: string[] = []
  function append(blocks: AstNode[], style: string): boolean {
    for (const block of blocks) {
      if (block.t === 'Para' || block.t === 'Plain') {
        owner?.grow('DOCX expected note paragraph', 16)
        styles.push(style)
      } else if (block.t === 'Div') {
        const attrs = block.c[0] as [string, string[], [string, string][]]
        const name = attrs[2].find(([key]) => key === 'custom-style')?.[1]
        if (!append(block.c[1] as AstNode[], (name && refs?.get(name)) || style)) return false
      } else return false
    }
    return true
  }
  return { styles, complete: append(note.c as AstNode[], nativeParagraph), wrapped: (note.c[0] as AstNode)?.t === 'Div' }
}

// Called after role/style preparation, on the owned AST. Only a chain of
// leading Divs can justify Pandoc's synthetic marker-only paragraph.
export function prepareDocxNotes(document: PandocDocument, owner?: RuntimeLease, refs?: DocxReference): NotePlan {
  const nativeParagraph = refs?.paragraphs.get('Footnote Text') ?? 'FootnoteText'
  const nativeMarker = refs?.marker ?? 'FootnoteReference'
  const used = new Set<string>(), notes: AstNode[] = []
  function visit(value: unknown) {
    if (typeof value === 'string') {
      // The ID space is ASCII, so no normalization of arbitrary source text
      // (or its allocation) is necessary to rule out collisions.
      if (privateBookmarkName.test(value)) {
        owner?.grow('DOCX bookmark collision index', 128 + 2 * value.length)
        used.add(value.toLowerCase())
      }
    } else if (value && typeof value === 'object') {
      const node = value as AstNode
      if (node.t === 'Note') { owner?.grow('DOCX native note expectation', 256); notes.push(node) }
      for (const key in value) if (Object.hasOwn(value, key)) visit((value as Record<string, unknown>)[key])
    }
  }
  visit(document)
  if (notes.length) {
    if (refs?.paragraphs.get('Footnote Text') === null || refs?.marker === null)
      throw invalidDocx('Native note style requires a stable Word style ID', 'word/styles.xml')
    if (nativeParagraph.length > wordStyleLimit || nativeMarker.length > wordStyleLimit)
      throw invalidDocx(idLengthMessage, 'word/styles.xml')
  }
  let serial = 0
  const bookmarks = new Map<string, Paragraphs>(), directCounts = new Map<number, number>()
  for (const note of notes) {
    let first = note.c[0] as AstNode | undefined
    while (first?.t === 'Div') first = (first.c[1] as AstNode[])[0]
    if (!first || !['Para', 'Plain'].includes(first.t) || !first.c.length)
      throw failure('unsupported_rule', 'pandoc.export', 'Cannot qualify empty or structural leading note block')
    const shape = paragraphPrefix(note, nativeParagraph, refs?.paragraphs, owner)
    if (shape.wrapped || !shape.complete || shape.styles.some(id => id !== nativeParagraph)) {
      let name: string
      do { name = 'IdmlNote' + serial++ } while (used.has(name.toLowerCase()) || refs?.bookmarks.has(name.toLowerCase()))
      owner?.grow('DOCX private bookmark span', 512)
      bookmarks.set(name, shape)
      first.c = [{ t: 'Span', c: [[name, [], []], first.c] }]
    } else directCounts.set(shape.styles.length, (directCounts.get(shape.styles.length) ?? 0) + 1)
  }
  return { count: notes.length, bookmarks, directCounts, nativeMarker, nativeParagraph }
}

const footnotes = 'word/footnotes.xml'
function requireShape(condition: unknown, message: string, part: string = footnotes): asserts condition {
  if (!condition) throw invalidDocx(message, part)
}
function only(nodes: XmlElement[], message: string, path = footnotes) {
  requireShape(nodes.length === 1, message, path)
  return nodes[0]
}
function markerRun(marker: XmlElement, nativeMarker: string, path = footnotes) {
  const run = marker.parent
  requireShape(isElement(run, 'r') && run, 'Expected native note marker in a run', path)
  const props = run.children.find(n => isElement(n, 'rPr'))
  requireShape(attribute(props?.children.find(n => isElement(n, 'rStyle')), 'val') === nativeMarker,
    'Expected native FootnoteReference marker style', path)
  return run
}
function namespace(node: XmlElement | undefined, prefix: string): string | undefined {
  for (let at = node; at; at = at.parent) if (Object.hasOwn(at.tag.ns, prefix)) return at.tag.ns[prefix]
}

// A synthetic marker paragraph has only the stock paragraph style and marker
// run. Reject extra attributes, character data, comments or extensions outside
// that run: removing the paragraph must never discard an authored construct.
function markerParagraph(part: XmlPart, p: XmlElement, run: XmlElement, nativeParagraph: string) {
  const [props, sibling] = p.children
  const style = props?.children[0]
  requireShape(sibling === run && p.children.length === 2 && isElement(props, 'pPr') &&
    props.children.length === 1 && isElement(style, 'pStyle') && attribute(style, 'val') === nativeParagraph &&
    Object.keys(p.tag.attributes).length === 0 && Object.keys(props.tag.attributes).length === 0 &&
    Object.keys(style.tag.attributes).length === 1 && style.tag.isSelfClosing, 'Unexpected synthetic note paragraph properties')
  const white = (a: number, b: number) => /^[\x20\t\r\n]*$/.test(part.source.slice(a, b))
  const close = (node: XmlElement) => part.source.lastIndexOf('</', node.end - 1)
  requireShape(white(p.openEnd, props.start) && white(props.openEnd, style.start) &&
    white(style.end, close(props)) && white(props.end, run.start) && white(run.end, close(p)),
    'Unexpected content in synthetic note paragraph')
  requireShape(run.children.length === 2 && isElement(run.children[0], 'rPr') && isElement(run.children[1], 'footnoteRef'),
    'Unexpected content in native marker run')
}

// Authored wrapper bookmarks may surround the entire first paragraph. A
// leading table or other authored block cannot be hidden by filtering for p.
function checkMarkerPosition(note: XmlElement, p: XmlElement, run: XmlElement) {
  const first = note.children.find(n => !isElement(n, 'bookmarkStart'))
  requireShape(first === p && p.children[isElement(p.children[0], 'pPr') ? 1 : 0] === run,
    'Expected native marker at the start of the first note paragraph')
}

function inspectNotes(part: XmlPart, plan: NotePlan, calls: Set<string>, scratch?: RuntimeLease) {
  requireShape(isElement(part.root, 'footnotes'), 'Expected footnotes root')
  const startIds = new Map<string, number>()
  const starts = new Map<string, XmlElement>(), ends = new Map<string, XmlElement[]>()
  const refs = new Map<XmlElement, XmlElement[]>()
  for (const node of part.elements) {
    if (isElement(node, 'bookmarkStart')) {
      const id = attribute(node, 'id')
      if (id) startIds.set(id, (startIds.get(id) ?? 0) + 1)
      const name = attribute(node, 'name')
      if (name && plan.bookmarks.has(name)) {
        requireShape(!starts.has(name), 'Duplicate private note bookmark')
        starts.set(name, node)
      }
    } else if (isElement(node, 'bookmarkEnd')) {
      const id = attribute(node, 'id')
      if (id) { const group = ends.get(id) ?? []; group.push(node); ends.set(id, group) }
    } else if (isElement(node, 'footnoteRef')) {
      let note = node.parent
      while (note && !isElement(note, 'footnote')) note = note.parent
      requireShape(note, 'Native marker outside footnote')
      const group = refs.get(note) ?? []
      group.push(node)
      refs.set(note, group)
    }
  }
  requireShape(starts.size === plan.bookmarks.size, 'Missing private note bookmark')
  const targets = new Map<XmlElement, { target: XmlElement; shape: Paragraphs }>(), edits: XmlEdit[] = []
  for (const [name, start] of starts) {
    const id = attribute(start, 'id')
    requireShape(id && startIds.get(id) === 1, 'Missing or ambiguous private bookmark ID')
    const end = only(ends.get(id) ?? [], 'Missing or duplicated private bookmark end')
    const target = start.parent, note = target?.parent
    requireShape(target && isElement(target, 'p') && note && isElement(note, 'footnote') &&
      end.parent === target && start.end <= end.start && !targets.has(note), 'Unexpected private note bookmark placement')
    requireShape(start.tag.isSelfClosing && end.tag.isSelfClosing && target.children.some(n =>
      n.start >= start.end && n.end <= end.start && !isElement(n, 'bookmarkStart') && !isElement(n, 'bookmarkEnd')),
      'Private note bookmark has no authored content')
    targets.set(note, { target, shape: plan.bookmarks.get(name)! })
    for (const node of [start, end]) edits.push({ start: node.start, end: node.end, value: '' })
  }
  const seen = new Set<string>(), remaining = new Map(plan.directCounts)
  for (const note of part.root.children) {
    requireShape(isElement(note, 'footnote'), 'Unexpected footnotes child')
    const type = attribute(note, 'type')
    if (type === 'separator' || type === 'continuationSeparator') continue
    const id = attribute(note, 'id')
    requireShape(id && calls.has(id) && !seen.has(id), 'Native note and body reference IDs differ')
    seen.add(id)
    const run = markerRun(only(refs.get(note) ?? [], 'Expected exactly one native note marker'), plan.nativeMarker)
    const paragraphs = note.children.filter(n => isElement(n, 'p'))
    const first = paragraphs[0], match = targets.get(note), target = match?.target
    requireShape(first && run.parent === first, 'Native note marker outside first paragraph')
    const synthetic = target !== undefined && target !== first
    const authored = synthetic ? paragraphs.slice(1) : paragraphs
    if (match) {
      const { styles, complete, wrapped } = match.shape
      requireShape(!synthetic || wrapped, 'Unexpected synthetic paragraph in direct native note')
      requireShape(authored.length >= styles.length && (!complete || authored.length === styles.length),
        'Native note paragraph count differs from input')
    } else {
      const left = remaining.get(authored.length) ?? 0
      requireShape(left > 0, 'Unexpected native note paragraph count')
      remaining.set(authored.length, left - 1)
    }
    const expected = match?.shape.styles
    for (let i = 0; i < (expected?.length ?? authored.length); i++) {
      const props = authored[i].children[0]
      requireShape(isElement(props, 'pPr') &&
        attribute(props.children.find(n => isElement(n, 'pStyle')), 'val') === (expected?.[i] ?? plan.nativeParagraph),
        'Native note paragraph style differs from the resolved reference or Footnote Text')
    }
    if (!synthetic) {
      checkMarkerPosition(note, first, run)
      requireShape(first.children.some(n => n.start >= run.end && !isElement(n, 'bookmarkEnd') && !isElement(n, 'bookmarkStart')),
        'Direct native note marker lacks authored content')
      continue
    }
    markerParagraph(part, first, run, plan.nativeParagraph)
    const siblings = note.children.slice(0, note.children.indexOf(target))
    requireShape(siblings[0] === first && siblings.slice(1).every(n => isElement(n, 'bookmarkStart')),
      'Intervening content before planned native note paragraph')
    // The original run is moved verbatim. Its inherited namespaces must have
    // the same meanings after the move.
    const prefixes = new Set<string>()
    function collect(node: XmlElement) {
      prefixes.add(node.tag.prefix)
      for (const attr of Object.values(node.tag.attributes)) if (attr.prefix) prefixes.add(attr.prefix)
      for (const child of node.children) collect(child)
    }
    collect(run)
    for (const prefix of prefixes) requireShape(namespace(first, prefix) === namespace(target, prefix),
      'Conflicting namespace scopes around native marker')
    const props = target.children[0]
    const at = isElement(props, 'pPr') ? props.end : target.openEnd
    const prefix = target.tag.prefix ? target.tag.prefix + ':' : ''
    // Match the writer's separator for a direct Para. The source content,
    // including a leading tab or space, stays in its original runs.
    const space = '<' + prefix + 'r><' + prefix + 't xml:space="preserve"> </' + prefix + 't></' + prefix + 'r>'
    edits.push({ start: first.start, end: first.end, value: '' },
      { start: at, end: at, value: part.source.slice(run.start, run.end) + space })
  }
  requireShape(seen.size === calls.size && seen.size === plan.count, 'Native note count differs from writer input')
  if (edits.length) return applyXmlEdits(part, edits, scratch)
}

export async function finalizeDocxNotes(parts: DocxParts, plan: NotePlan, owner?: RuntimeLease) {
  if (!plan.count) return
  const calls = new Set<string>()
  await parts.xml('word/document.xml', part => {
    requireShape(isElement(part.root, 'document'), 'Expected Word document root', part.path)
    for (const node of part.elements) {
      if (isElement(node, 'bookmarkStart')) requireShape(!plan.bookmarks.has(attribute(node, 'name') ?? ''),
        'Misplaced private note bookmark', part.path)
      if (!isElement(node, 'footnoteReference')) continue
      markerRun(node, plan.nativeMarker, part.path)
      const id = attribute(node, 'id')
      requireShape(id && !calls.has(id), 'Missing or duplicate body note reference', part.path)
      owner?.grow('DOCX body note reference', 128 + 2 * id.length)
      calls.add(id)
    }
  })
  const stories = new Set<string>()
  function rememberStory(path: string) {
    if (path === 'word/document.xml' || stories.has(path)) return
    owner?.grow('DOCX story path for private bookmark verification', 128 + 2 * path.length)
    stories.add(path)
  }
  await parts.xml('word/_rels/document.xml.rels', (part, scratch) =>
    checkFootnoteRelationship(part, scratch, plan.bookmarks.size ? rememberStory : undefined))
  await parts.xml('[Content_Types].xml', (part, scratch) => {
    const manifest = readContentTypes(part, scratch)
    requireShape(manifest.typeOf(footnotes) === 'application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml',
      'Unexpected footnotes content type', part.path)
    if (plan.bookmarks.size) for (const path of parts.paths()) {
      // Keep the canonical guard for orphan writer members. Declared types
      // and internal story relationships independently identify alternate paths.
      if (manifest.isStory(path) || /^word\/(footnotes|endnotes|comments|header\d+|footer\d+)\.xml$/.test(path))
        rememberStory(path)
    }
  })
  await parts.xml(footnotes, (part, scratch) => inspectNotes(part, plan, calls, scratch))
  for (const path of stories) {
    await parts.xml(path, part => {
      for (const node of part.elements) {
        if (isElement(node, 'bookmarkStart')) requireShape(!plan.bookmarks.has(attribute(node, 'name') ?? ''),
          'Unexpected private note bookmark in finalized Word story', path)
        if (isElement(node, 'footnoteRef') && path === footnotes) {
          const run = markerRun(node, plan.nativeMarker), p = run.parent
          requireShape(p?.parent && isElement(p, 'p'), 'Native marker outside footnote paragraph')
          checkMarkerPosition(p.parent, p, run)
        }
      }
    })
  }
}
