import type { PandocDocument } from './types.js'

type PandocNode = { t: string; c: unknown }
type Attr = [string, string[], [string, string][]]

function hasIdentity([id, , attributes]: Attr) {
  return Boolean(id) || attributes.some(([name]) => name === 'data-idml-tag')
}

function hasContent(value: unknown): boolean {
  const { t, c } = value as PandocNode
  switch (t) {
    case 'Space': case 'SoftBreak': case 'LineBreak':
      return false
    case 'Str':
      return /\S/u.test(c as string)
    case 'Emph': case 'Underline': case 'Strong': case 'Strikeout':
    case 'Superscript': case 'Subscript': case 'SmallCaps':
      return (c as unknown[]).some(hasContent)
    case 'Span': {
      const [attr, inlines] = c as [Attr, unknown[]]
      return hasIdentity(attr) || inlines.some(hasContent)
    }
    case 'Quoted':
      return (c as [unknown, unknown[]])[1].some(hasContent)
    case 'Cite': {
      const [citations, inlines] = c as [unknown[], unknown[]]
      return citations.length > 0 || inlines.some(hasContent)
    }
    case 'Code': {
      const [attr, text] = c as [Attr, string]
      return Boolean(attr[0]) || /\S/u.test(text)
    }
    default:
      // Preserve opaque and semantic inlines for the writer and its content policy.
      return true
  }
}

function prune(value: unknown): boolean {
  if (value === null || typeof value !== 'object') return false
  if (Array.isArray(value)) {
    let kept = 0
    for (const entry of value) if (!prune(entry)) value[kept++] = entry
    value.length = kept
    return false
  }
  const node = value as PandocNode
  if ((node.t === 'Para' || node.t === 'Plain') && !(node.c as unknown[]).some(hasContent)) return true

  const fields = value as Record<string, unknown>
  for (const key in fields) if (Object.hasOwn(fields, key)) prune(fields[key])

  if (node.t === 'Div') {
    const [attr, blocks] = node.c as [Attr, unknown[]]
    return !hasIdentity(attr) && blocks.length === 0
  }
  if (node.t === 'BlockQuote') return (node.c as unknown[]).length === 0
  if (node.t === 'Figure' || node.t === 'Table') {
    const caption = (node.c as [Attr, [unknown[] | null, unknown[]]])[1]
    if (caption[0] && !caption[0].some(hasContent)) caption[0] = null
  }
  return false
}

// The writer snapshot owns these arrays. Compact block lists without copying them.
export function omitEmptyMarkdownParagraphs(document: PandocDocument) {
  prune(document.blocks)
}
