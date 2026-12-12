import { attribute, isElement, word, type XmlPart, type XmlElement } from './docx/xml.js'
import { failure } from './pandoc/error.js'
import type { RuntimeLease } from './runtime-accounting.js'

const office = 'urn:oasis:names:tc:opendocument:xmlns:office:1.0'
const style = 'urn:oasis:names:tc:opendocument:xmlns:style:1.0'
const text = 'urn:oasis:names:tc:opendocument:xmlns:text:1.0'
const odf = 'urn:oasis:names:tc:opendocument:xmlns:'
const drawing = odf + 'drawing:1.0'
const xlink = 'http://www.w3.org/1999/xlink'
const rels = 'http://schemas.openxmlformats.org/package/2006/relationships'
const types = 'http://schemas.openxmlformats.org/package/2006/content-types'
const manifest = 'urn:oasis:names:tc:opendocument:xmlns:manifest:1.0'
const strictWord = 'http://purl.oclc.org/ooxml/wordprocessingml/main'
const xmlName = /(?:\.(?:xml|rels|rdf|svg|vml))$/i

function checkTarget(target: string, part: string, hyperlink: boolean) {
  function refused(): never { throw failure('composition-unsafe-link', 'pandoc.export', 'Unqualified Office link target', part) }
  if (target !== target.trim() || /[\u0000-\u001f\u007f]/.test(target)) refused()
  if (target.startsWith('#')) return
  let url: URL
  try { url = new URL(target, 'https://package.invalid/') } catch { return refused() }
  let path: string
  try { path = decodeURIComponent(url.pathname) } catch { return refused() }
  if (/\.(?:indd|indb)$/i.test(path)) refused()
  if (!hyperlink && (/^[a-z][a-z0-9+.-]*:/i.test(target) || /^[\\/]{2}/.test(target))) refused()
  if (hyperlink && !/^(?:https?:\/\/|mailto:)/i.test(target)) refused()
  if (/^[a-z][a-z0-9+.-]*:/i.test(target) && !['http:', 'https:', 'mailto:'].includes(url.protocol)) refused()
}

// Inspect the package that can donate Office content, and inspect the final
// package independently. XML namespace identity also covers renamed prefixes.
export class ComposedOffice {
  private readonly named = new Map<string, Map<string, number>>()
  private readonly requiredMembers = new Map<string, string>()
  private sections = 0
  private sectionRestart?: string

  constructor(private readonly reference = false, private readonly owner?: RuntimeLease) {}

  inspectPart(path: string) {
    if (/(?:^|\/)(?:Basic|Scripts|embeddings|activeX)(?:\/|$)|(?:^|\/)vbaProject\.bin$/i.test(path))
      throw failure('composition-unsupported-part', 'pandoc.export', 'Embedded executable or opaque Office content', path)
    return xmlName.test(path)
  }

  inspect(part: XmlPart) {
    const path = part.path
    const unsafeField = () => failure('composition-unsafe-field', 'pandoc.export', 'Unqualified Office field or linked content', path)
    const numbering = () => failure('composition-note-numbering', 'pandoc.export', 'Footnotes require continuous numbering from one', path)
    for (const node of part.elements) {
      const { local, uri } = node.tag
      if (uri === rels && local === 'Relationship') {
        const type = attribute(node, 'Type', '') ?? ''
        const target = attribute(node, 'Target', '')
        const hyperlink = type === 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink' ||
          type === 'http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink'
        if (!hyperlink && attribute(node, 'TargetMode', '') === 'External')
          throw failure('composition-unsafe-link', 'pandoc.export', 'Office content requires an embedded package member', path)
        if (target) checkTarget(target, path, hyperlink)
        if (type.endsWith('/image')) this.requireMember(target, path, 'relationship')
        if (/\/(?:aFChunk|oleObject|package|attachedTemplate|vbaProject|control)$/i.test(type)) throw unsafeField()
      }
      if (attribute(node, 'base', 'http://www.w3.org/XML/1998/namespace'))
        throw failure('composition-unsafe-link', 'pandoc.export', 'Inherited XML base can redirect Office links', path)
      if ((uri === text && (local === 'section-source' || local === 'dde-connection-decl')) ||
          (uri === office && local === 'dde-source'))
        throw failure('composition-unsafe-link', 'pandoc.export', 'Linked OpenDocument content cannot be composed', path)
      for (const a of Object.values(node.tag.attributes)) {
        if (!['href', 'althref', 'src'].includes(a.local) || !a.value) continue
        const odfElement = uri.startsWith(odf)
        const navigation = local === 'a' && a.local === 'href' &&
          (!odfElement || (a.uri === xlink && (uri === text || uri === drawing)))
        checkTarget(a.value, path, navigation)
        if (navigation) continue
        if (odfElement) {
          // Draw objects such as Pandoc's native MathML formula name a
          // subdocument directory. Its actual content.xml must exist.
          const object = uri === drawing && local === 'object'
          const image = (uri === drawing && ['image', 'fill-image'].includes(local)) ||
            (uri === style && local === 'background-image')
          if (a.uri !== xlink || a.local !== 'href' || (!object && !image))
            throw failure('composition-unsafe-link', 'pandoc.export', 'Unsupported linked OpenDocument content', path)
          this.requireMember(a.value, path, object ? 'subdocument' : 'part')
        } else if (local === 'image' || local === 'imagedata' || (uri === 'urn:schemas-microsoft-com:vml' && a.local === 'src')) {
          this.requireMember(a.value, path, 'part')
        }
      }
      if (uri === word || uri === strictWord) {
        if (local === 'altChunk' || local === 'subDoc' || local === 'object') throw unsafeField()
        if (['instrText', 'delInstrText', 'fldSimple'].includes(local)) {
          const instruction = local === 'fldSimple' ? attribute(node, 'instr', uri)
            : part.source.slice(node.openEnd, part.source.lastIndexOf('</', node.end - 1))
          if (!instruction || !/^\s*(?:PAGE|NUMPAGES)(?:\s+\\\*\s+MERGEFORMAT)?\s*$/i.test(instruction)) throw unsafeField()
        }
        if (local === 'sectPr' && path === 'word/document.xml') this.sections++
        if (isElement(node.parent, 'footnotePr', uri)) {
          const value = attribute(node, 'val', uri)
          if (local === 'numRestart' && value === 'eachSect') this.sectionRestart = path
          else if ((local === 'numStart' && value !== '1') || (local === 'numRestart' && value !== 'continuous')) throw numbering()
        }
      }
      if (uri === text && local === 'notes-configuration' && attribute(node, 'note-class', text) !== 'endnote') {
        const start = attribute(node, 'start-value', text), restart = attribute(node, 'start-numbering-at', text)
        if (isElement(node.parent, 'section-properties', style)) throw numbering()
        if ((start !== undefined && start !== '0') || (restart !== undefined && restart !== 'document')) throw numbering()
      }
      if (uri === office && ['scripts', 'event-listeners'].includes(local) && node.children.length) throw unsafeField()
      if (uri === types || uri === manifest) {
        const type = attribute(node, 'ContentType', '') ?? attribute(node, 'media-type', manifest)
        const name = attribute(node, 'PartName', '') ?? attribute(node, 'full-path', manifest)
        if (type && /(?:\+xml|\/xml)$/.test(type) && name && !xmlName.test(name))
          throw failure('composition-unsupported-part', 'pandoc.export', 'Unqualified XML package part', name)
        if (uri === types && local === 'Default' && type && /(?:\+xml|\/xml)$/.test(type) &&
            !xmlName.test('x.' + attribute(node, 'Extension', '')))
          throw failure('composition-unsupported-part', 'pandoc.export', 'Unqualified XML part extension', path)
      }
      if (this.reference && path === 'styles.xml' && isElement(node, 'style', style) &&
          isElement(node.parent, 'styles', office) && node.parent?.parent === part.root && isElement(part.root, 'document-styles', office))
        this.indexStyle(node)
    }
  }

  private requireMember(target: string | undefined, part: string, kind: 'relationship' | 'part' | 'subdocument') {
    const invalid = () => failure('composition-unsafe-link', 'pandoc.export', 'Linked content must resolve to an embedded package member', part)
    if (!target || target.includes('?')) throw invalid()
    const base = kind === 'relationship' ? part.replace(/(^|\/)_rels\//, '$1').slice(0, -5) : part
    let name: string
    try { name = decodeURIComponent(target.split('#', 1)[0]) } catch { throw invalid() }
    if (!name || name.includes('\\') || name.startsWith('//') || /[\u0000-\u001f]/.test(name)) throw invalid()
    if ((kind !== 'relationship' && name.startsWith('/')) || /^[a-z][a-z0-9+.-]*:/i.test(name)) throw invalid()
    const components = name.startsWith('/') ? [] : base.split('/').slice(0, -1)
    for (const item of name.split('/')) {
      if (item === '..') { if (!components.pop()) throw invalid() }
      else if (item && item !== '.') components.push(item)
    }
    if (kind === 'subdocument') {
      if (!components.length || !name.split('/').some(part => part && part !== '.' && part !== '..')) throw invalid()
      components.push('content.xml')
    }
    const member = components.join('/')
    if (!this.requiredMembers.has(member)) {
      this.owner?.grow('embedded Office member target', 192 + 2 * (member.length + part.length))
      this.requiredMembers.set(member, part)
    }
  }

  private indexStyle(node: XmlElement) {
    const name = attribute(node, 'name', style), family = attribute(node, 'family', style)
    if (!name?.startsWith('IDML-') || !family) return
    this.owner?.grow('ODT reference style family', 192 + 2 * (name.length + family.length))
    const families = this.named.get(name) ?? new Map<string, number>()
    families.set(family, (families.get(family) ?? 0) + 1)
    this.named.set(name, families)
  }

  verifyStyles(expected: Map<string, string>) {
    for (const [name, family] of expected) {
      const families = this.named.get(name)
      if (families?.get(family) !== 1)
        throw failure('composition-reference-style', 'pandoc.export', 'Expected one named ODT ' + family + ' style: ' + name, 'styles.xml')
    }
  }

  finish(members: ReadonlySet<string>) {
    for (const [member, part] of this.requiredMembers) if (!members.has(member))
      throw failure('composition-unsafe-link', 'pandoc.export', 'Linked content has no embedded package member: ' + member, part)
    if (this.sectionRestart && this.sections > 1)
      throw failure('composition-note-numbering', 'pandoc.export', 'Footnotes restart across Word sections', this.sectionRestart)
  }
}
