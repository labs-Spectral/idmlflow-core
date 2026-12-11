import { readFileSync } from 'node:fs'
import { describe, expect, it, vi } from 'vitest'

interface MarkdownResult {
  bytes: Uint8Array
  files: Record<string, Uint8Array>
  receipt: object
}

type Project = (...args: unknown[]) => Promise<MarkdownResult>

function loadExample(projectDocument: Project) {
  const guide = readFileSync(new URL('../docs/api.md', import.meta.url), 'utf8')
  const section = guide.split('### Markdown media directory\n')[1]?.split('\n### ')[0] ?? ''
  const snippets = [...section.matchAll(/```js\n([\s\S]*?)\n```/g)].map((match) => match[1])
  const source = snippets.join('\n').replace(/^import .* from '@spectral_labs\/idmlflow'$/m, '')
    .replace(/^export /gm, '')
  return new Function('projectDocument', `${source}\nreturn { writeMarkdown, exportMarkdown, exportChapters }`)(
    projectDocument,
  ) as {
    writeMarkdown: (directory: Directory, name: string, result: MarkdownResult) => Promise<object>
    exportMarkdown: (runtime: { convert: Project }, files: unknown[], mapping: object, directory: Directory) => Promise<object>
    exportChapters: (client: object, port: object, budget: object, chapters: Chapter[]) => Promise<object[]>
  }
}

interface Chapter {
  mapped: object
  resourceHost: object
  directory: Directory
  documentName: string
}

interface Directory {
  getDirectoryHandle: (name: string, options: { create: true }) => Promise<Directory>
  getFileHandle: (name: string, options: { create: true }) => Promise<{
    createWritable: () => Promise<{
      write: (bytes: Uint8Array) => Promise<void>
      close: () => Promise<void>
    }>
  }>
}

function caseInsensitiveDestination() {
  const directories = new Set<string>()
  const files = new Map<string, Uint8Array>()
  const names = new Map<string, string>()
  function directory(prefix: string): Directory {
    function lookup(name: string) {
      const path = `${prefix}${name}`
      const key = path.toLowerCase()
      const spelling = names.get(key) ?? path
      names.set(key, spelling)
      return spelling
    }
    return {
      async getDirectoryHandle(name, { create }) {
        const path = lookup(name)
        if (!create || files.has(path)) throw Error(`Cannot create directory ${path}`)
        directories.add(path)
        return directory(`${path}/`)
      },
      async getFileHandle(name, { create }) {
        const path = lookup(name)
        if (!create || directories.has(path)) throw Error(`Cannot create file ${path}`)
        if (!files.has(path)) files.set(path, new Uint8Array())
        return {
          async createWritable() {
            let pending: Uint8Array
            return {
              async write(bytes) { pending = bytes.slice() },
              async close() { files.set(path, pending) },
            }
          },
        }
      },
    }
  }
  return { directory: directory(''), directories, files }
}

const bytes = (text: string) => new TextEncoder().encode(text)
const png = Uint8Array.of(137, 80, 78, 71, 1)
const otherPng = Uint8Array.of(137, 80, 78, 71, 2)

describe('Markdown persistence example', () => {
  it('rejects case-distinct sidecars before touching the browser destination', async () => {
    const destination = caseInsensitiveDestination()
    const result = {
      bytes: bytes('![A](media/r-Logo.png) ![B](media/r-logo.png)\n'),
      files: { 'media/r-Logo.png': png, 'media/r-logo.png': otherPng },
      receipt: { media: ['media/r-Logo.png', 'media/r-logo.png'] },
    }
    const convert = vi.fn().mockResolvedValue(result)
    const { exportMarkdown } = loadExample(vi.fn())
    const outcome = exportMarkdown({ convert }, [], {}, destination.directory)
    await outcome.catch(() => {})

    expect.soft([...destination.directories]).toEqual([])
    expect.soft([...destination.files]).toEqual([])
    await expect(outcome).rejects.toThrow(/media\/r-Logo\.png.*media\/r-logo\.png/)
  })

  it('preflights a chapter filename against its sidecar directory', async () => {
    const destination = caseInsensitiveDestination()
    const result = {
      bytes: bytes('![Logo](media/r-Logo.png)\n'),
      files: { 'media/r-Logo.png': png },
      receipt: { media: ['media/r-Logo.png'] },
    }
    const { exportChapters } = loadExample(vi.fn().mockResolvedValue(result))
    const outcome = exportChapters({}, {}, {}, [
      { mapped: {}, resourceHost: {}, directory: destination.directory, documentName: 'MEDIA' },
    ])
    await outcome.catch(() => {})

    expect.soft([...destination.directories]).toEqual([])
    expect.soft([...destination.files]).toEqual([])
    await expect(outcome).rejects.toThrow(/MEDIA.*media\/r-Logo\.png/)
  })

  it('preflights the main filename with flat sidecars', async () => {
    const destination = caseInsensitiveDestination()
    const { writeMarkdown } = loadExample(vi.fn())
    const outcome = writeMarkdown(destination.directory, 'R-LOGO.PNG', {
      bytes: bytes('![Logo](r-Logo.png)\n'),
      files: { 'r-Logo.png': png },
      receipt: { media: ['r-Logo.png'] },
    })
    await outcome.catch(() => {})

    expect.soft([...destination.directories]).toEqual([])
    expect.soft([...destination.files]).toEqual([])
    await expect(outcome).rejects.toThrow(/R-LOGO\.PNG.*r-Logo\.png/)
  })

  it('persists a single sidecar snapshot at its exact nested path and returns the browser receipt', async () => {
    const destination = caseInsensitiveDestination()
    const sidecar = vi.fn().mockReturnValueOnce(png).mockReturnValue(otherPng)
    const markdown = bytes('![Logo](media/r-Logo.png) ![Other](media/r-Other.png)\n')
    const receipt = { media: ['media/r-Logo.png', 'media/r-Other.png'] }
    const convert = vi.fn().mockResolvedValue({
      bytes: markdown,
      files: {
        get 'media/r-Logo.png'() { return sidecar() },
        'media/r-Other.png': otherPng,
      },
      receipt,
    })
    const { exportMarkdown } = loadExample(vi.fn())

    await expect(exportMarkdown({ convert }, [], {}, destination.directory)).resolves.toBe(receipt)
    expect(convert).toHaveBeenCalledWith([], {}, { format: 'markdown' }, { markdownMediaDirectory: 'media' })
    expect(sidecar).toHaveBeenCalledTimes(1)
    expect([...destination.directories]).toEqual(['media'])
    expect([...destination.files]).toEqual([
      ['Document.md', markdown], ['media/r-Logo.png', png], ['media/r-Other.png', otherPng],
    ])
  })

  it('persists exact flat sidecar keys without creating subdirectories', async () => {
    const destination = caseInsensitiveDestination()
    const { writeMarkdown } = loadExample(vi.fn())
    const markdown = bytes('![Logo](r-Logo.png)\n')
    const receipt = { media: ['r-Logo.png'] }

    await expect(writeMarkdown(destination.directory, 'Chapter.md', {
      bytes: markdown, files: { 'r-Logo.png': png }, receipt,
    })).resolves.toBe(receipt)
    expect([...destination.directories]).toEqual([])
    expect([...destination.files]).toEqual([['Chapter.md', markdown], ['r-Logo.png', png]])
  })

  it('returns per-chapter receipts and creates no subdirectory for a chapter without sidecars', async () => {
    const destination = caseInsensitiveDestination()
    const markdown = bytes('# Chapter\n')
    const receipt = { media: [] }
    const project = vi.fn().mockResolvedValue({ bytes: markdown, files: {}, receipt })
    const { exportChapters } = loadExample(project)
    const [saved] = await exportChapters({}, {}, {}, [
      { mapped: {}, resourceHost: {}, directory: destination.directory, documentName: 'Chapter.md' },
    ])

    expect(saved).toBe(receipt)
    expect(project).toHaveBeenCalledWith({}, {}, { format: 'markdown' }, {}, {}, {
      budget: {}, markdownMediaDirectory: 'media',
    })
    expect([...destination.directories]).toEqual([])
    expect([...destination.files]).toEqual([['Chapter.md', markdown]])
  })
})
