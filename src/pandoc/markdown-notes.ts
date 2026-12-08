import type { RuntimeLease } from '../runtime-accounting.js'
import { failure } from './error.js'

type Inline = { t: string; c: unknown[] }

// Pandoc 3.9 emits literal indentation in fenced note-body Divs. Its reader
// recognizes character references after block parsing, recovering the original
// whitespace in prose. A detection pass stops at the first whitespace unit so
// the caller can protect literal references before spelling the indentation.
export function markdownNoteIndent(inlines: unknown[], action: 'detect' | 'spell', owner?: RuntimeLease): 'indent' | 'text' | undefined {
  for (const value of inlines) {
    const inline = value as { t: string; c: unknown }
    switch (inline.t) {
      case 'Space':
        if (action === 'detect') return 'indent'
        owner?.grow('Markdown note indentation', 192)
        inline.t = 'Str'
        inline.c = '&#32;'
        break
      case 'Str': {
        const text = inline.c as string
        let end = 0
        while (text.charCodeAt(end) === 9 || text.charCodeAt(end) === 32) {
          if (action === 'detect') return 'indent'
          end++
        }
        if (end) {
          // Cover prefix/suffix slices, both replacement passes and the result.
          owner?.grow('Markdown note indentation', 256 + 64 * end + 4 * text.length)
          const prefix = text.slice(0, end).replaceAll('\t', '&#9;').replaceAll(' ', '&#32;')
          inline.c = prefix + text.slice(end)
        }
        if (end < text.length) return 'text'
        break
      }
      case 'Emph': case 'Strong': case 'Underline': case 'Strikeout':
      case 'Superscript': case 'Subscript': case 'SmallCaps': {
        const first = markdownNoteIndent(inline.c as unknown[], action, owner)
        if (first) return first
        break
      }
      case 'Cite':
        if (((inline.c as unknown[])[0] as unknown[]).length) return 'text'
        // A zero-record citation renders its display inlines, like a Span.
        // falls through
      case 'Span': {
        const first = markdownNoteIndent((inline.c as unknown[])[1] as unknown[], action, owner)
        if (first) return first
        break
      }
      default: return 'text'
    }
  }
}

// Pandoc passes character references in Str through to its Markdown reader.
// Encode only the authored ampersands, once, before adding our own references.
export function protectMarkdownAmpersands(text: string, owner?: RuntimeLease): string {
  let count = 0
  for (let i = text.indexOf('&'); i >= 0; i = text.indexOf('&', i + 1)) count++
  if (!count) return text
  owner?.grow('Markdown literal ampersands', 128 + 4 * text.length + 64 * count)
  return text.replaceAll('&', '&#38;')
}

function hasSpanAttributes(span: Inline) {
  const [id, classes, pairs] = span.c[0] as [string, string[], unknown[]]
  return Boolean(id || classes.length || pairs.length)
}

// A bracketed citation immediately after the opening caret spells an inline
// note, even when there was no Note in the source. AuthorInText starts with @.
function firstRaisedInline(inlines: Inline[], start: number, end: number): Inline | undefined {
  for (let i = start; i < end; i++) {
    const inline = inlines[i]
    if (inline.t === 'Str' && !inline.c.length) continue
    if (inline.t === 'Span') {
      if (hasSpanAttributes(inline)) return inline
    } else if (inline.t !== 'Cite' || (inline.c[0] as unknown[]).length) {
      return inline
    }
    // An unadorned Span or an empty citation record list emits its contents.
    const contents = inline.c[1] as Inline[]
    const first = firstRaisedInline(contents, 0, contents.length)
    if (first) return first
  }
}

function checkRaisedStart(inlines: Inline[], start: number, end: number) {
  const first = firstRaisedInline(inlines, start, end)
  if (first?.t !== 'Cite') return
  const records = first.c[0] as { citationMode: { t: string } }[]
  if (records.length && records[0].citationMode.t !== 'AuthorInText') {
    throw failure('unsupported_rule', 'pandoc.export', 'Markdown reads a leading bracketed superscript citation as a note')
  }
}

function appendRaisedRun(result: Inline[], inlines: Inline[], start: number, end: number, owner?: RuntimeLease) {
  // Carets around a leading attributed span can become literal text. Keep its
  // single attribute tuple and raise its contents, then the rest of the run.
  while (start < end && inlines[start].t === 'Span' && hasSpanAttributes(inlines[start])) {
    const span = inlines[start++], contents = span.c[1] as Inline[]
    owner?.grow('Markdown raised span contents', 144)
    const raised: Inline[] = []
    appendRaisedRun(raised, contents, 0, contents.length, owner)
    span.c[1] = raised
    result.push(span)
  }
  if (end === start) return
  checkRaisedStart(inlines, start, end)
  const whole = start === 0 && end === inlines.length
  owner?.grow('Markdown superscript run', 512 + (whole ? 0 : 16 * (end - start)))
  result.push({ t: 'Superscript', c: whole ? inlines : inlines.slice(start, end) })
}

// Pandoc writes Superscript([Note]) as ^[^1]^, which its Markdown reader
// parses as an inline note containing "^1". Keep the structural call outside
// the carets, applying the original superscript to each neighboring text run.
function splitAtNotes(inlines: Inline[], owner?: RuntimeLease): Inline[] | undefined {
  if (inlines.length === 1 && inlines[0].t === 'Note') return inlines
  let result: Inline[] | undefined
  let start = 0

  for (let i = 0; i < inlines.length; i++) {
    const inline = inlines[i]
    if (inline.t !== 'Note') {
      // Keep the containing mark and its attributes once. Only its inline
      // contents inherit the superscript; never pass it into a note body.
      let children: Inline[]
      switch (inline.t) {
        case 'Emph': case 'Strong': case 'Underline': case 'Strikeout': case 'Subscript': case 'SmallCaps':
          children = inline.c as Inline[]
          break
        case 'Cite':
          // With zero citation records Pandoc emits the fallback inlines.
          if ((inline.c[0] as unknown[]).length) continue
          children = inline.c[1] as Inline[]
          break
        case 'Span': case 'Link': case 'Quoted': case 'Image':
          children = inline.c[1] as Inline[]
          break
        default: continue
      }
      const split = splitAtNotes(children, owner)
      if (!split) continue
      if (children === inline.c) inline.c = split
      else inline.c[1] = split
    }
    if (!result) {
      owner?.grow('Markdown note-call runs', 128)
      result = []
    }
    appendRaisedRun(result, inlines, start, i, owner)
    owner?.grow('Markdown note-call slot', 16)
    result.push(inline)
    start = i + 1
  }
  if (result) appendRaisedRun(result, inlines, start, inlines.length, owner)
  return result
}

// Adjacent emphasis delimiters can reparse as literal stars. Compact only
// sibling Emph wrappers, keeping every child in its original order.
function joinAdjacentEmphasis(items: unknown[], owner?: RuntimeLease) {
  let kept = 0
  for (let i = 0; i < items.length;) {
    const first = items[i] as Inline | null
    if (kept !== i) items[kept] = first
    kept++
    i++
    if (first?.t !== 'Emph') continue
    let end = i, length = first.c.length
    while ((items[end] as Inline | undefined)?.t === 'Emph') {
      length += (items[end++] as Inline).c.length
    }
    // Single marks and empty trailing marks need no additional child slots.
    if (length === first.c.length) { i = end; continue }
    // Admit the full resized backing array before increasing its length.
    let at = first.c.length
    owner?.grow('Markdown adjacent emphasis contents', 128 + 16 * length)
    first.c.length = length
    while (i < end) {
      const next = items[i++] as Inline
      for (const child of next.c) first.c[at++] = child
    }
  }
  if (kept !== items.length) items.length = kept
  return items
}

// Nested superscripts have already been visited. All nodes and arrays here
// belong to the writer snapshot. A single replacement reuses its array slot.
export function prepareMarkdownInlines(items: unknown[], owner?: RuntimeLease) {
  let expanded: unknown[] | undefined
  for (let i = 0; i < items.length; i++) {
    const inline = items[i] as Inline | null
    if (inline?.t === 'Superscript') checkRaisedStart(inline.c as Inline[], 0, inline.c.length)
    const runs = inline?.t === 'Superscript' ? splitAtNotes(inline.c as Inline[], owner) : undefined
    if (runs && runs.length > 1) {
      if (!expanded) {
        owner?.grow('Markdown writer inline sequence', 128 + 16 * items.length)
        expanded = items.slice(0, i)
      }
      owner?.grow('expanded Markdown inline slots', 16 * (runs.length - 1))
      for (const run of runs) expanded.push(run)
    } else if (expanded) {
      expanded.push(runs ? runs[0] : inline)
    } else if (runs) {
      items[i] = runs[0]
    }
  }
  return joinAdjacentEmphasis(expanded ?? items, owner)
}
