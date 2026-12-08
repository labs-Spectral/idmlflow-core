import type { RuntimeAccounting } from '../runtime-accounting.js'
import { markupBytes } from './budget.js'
import { parseFragment, type DefaultTreeAdapterTypes } from 'parse5'
import { failure } from './error.js'
import type { PandocAstFormat, PandocDocument } from './types.js'

type Node = { t: string; c: unknown[] }
const reserved = new Set(['stdin', 'stdout', 'stderr', 'warnings', 'output.md', 'output.docx', 'output.odt', 'output.epub'])
export function checkFilename(name: string) {
  if (typeof name !== 'string' || !name || name === '.' || name === '..' || reserved.has(name) ||
    /[\\/:%?#\p{Cc}\p{Cs}]/u.test(name)) throw failure('invalid_contract', 'pandoc.resources', 'Invalid or reserved Pandoc VFS filename', typeof name === 'string' ? name : null)
}

function checkHtmlMedia(html: string, requireFile: (name: string) => void) {
  const pending: DefaultTreeAdapterTypes.ChildNode[] = [...parseFragment(html).childNodes]
  while (pending.length) {
    const node = pending.pop()!
    if (!('tagName' in node)) continue
    if (['video', 'source', 'img', 'audio'].includes(node.tagName) && !node.attrs.some(a => a.name === 'data-external')) {
      for (const { name, value } of node.attrs) {
        if ((name === 'src' || name === 'poster') && value) requireFile(value)
      }
    }
    for (const child of node.childNodes) pending.push(child)
    if ('content' in node) for (const child of (node as DefaultTreeAdapterTypes.Template).content.childNodes) pending.push(child)
  }
}

// Pandoc 3.9 EPUB stringifies a scalar metadata value. Only stylesheet
// metadata unwraps one MetaList first. Names are checked before invoking WASM.
type MetaPath = { t: string; c: unknown }
function metadataFilename(value: MetaPath): string {
  if (value.t === 'MetaString' || value.t === 'MetaBool') return String(value.c)
  if (value.t !== 'MetaInlines' && value.t !== 'MetaBlocks') return ''
  const parts: string[] = []
  function collect(element: unknown): void {
    if (Array.isArray(element)) { for (const item of element) collect(item); return }
    if (!element || typeof element !== 'object' || !('t' in element)) return
    const node = element as MetaPath
    const c = node.c as unknown[]
    switch (node.t) {
      case 'Str': parts.push(node.c as string); return
      case 'Code': case 'Math': parts.push(c[1] as string); return
      case 'Space': case 'SoftBreak': case 'LineBreak': parts.push(' '); return
      case 'RawInline': if (c[0] === 'html' && (c[1] as string).startsWith('<br')) parts.push(' '); return
      case 'Note': return
      case 'Cite': collect(c[1]); return
      case 'Quoted': {
        const single = (c[0] as MetaPath).t === 'SingleQuote'
        parts.push(single ? '‘' : '“')
        collect(c[1])
        parts.push(single ? '’' : '”')
        return
      }
      default: collect(c)
    }
  }
  collect(value.c)
  return parts.join('')
}

export function checkWriterResources(ast: PandocDocument, format: PandocAstFormat, files: ReadonlyMap<string, Uint8Array>, accounting?: RuntimeAccounting) {
  if (format === 'markdown') return
  function requireFile(name: string) {
    checkFilename(name)
    if (!files.has(name)) throw failure('resource_missing', 'pandoc.resources', 'Pandoc resource requires an explicit VFS file: ' + name, name)
  }
  if (format === 'epub') {
    const cover = ast.meta['cover-image'] as MetaPath | undefined
    if (cover) requireFile(metadataFilename(cover))
    const css = (ast.meta.css ?? ast.meta.stylesheet) as MetaPath | undefined
    if (css) {
      const paths = css.t === 'MetaList' ? css.c as MetaPath[] : [css]
      for (const path of paths) requireFile(metadataFilename(path))
    }
  }
  function visit(value: unknown) {
    if (!value || typeof value !== 'object') return
    const node = value as Node
    if (node.t === 'Image') {
      const attr = node.c[0] as [string, string[], [string, string][]]
      if (!(format === 'epub' && attr[2].some(([key]) => key === 'external'))) requireFile((node.c[2] as string[])[0])
    }
    if (format === 'epub' && (node.t === 'RawInline' || node.t === 'RawBlock') &&
        ['html', 'html4', 'html5'].includes(node.c[0] as string)) {
      const html = node.c[1] as string
      const graph = accounting?.reserve({ 'Pandoc HTML inspection': markupBytes(html, true) })
      try { checkHtmlMedia(html, requireFile) } finally { graph?.release() }
    }
    for (const child of Object.values(value)) visit(child)
  }
  visit(ast)
}
