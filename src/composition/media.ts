import type { PreparedChapter } from './chapter.js'
import type { WriterScope, VerifiedWriterFiles } from '../projection.js'
import { projectionFiles } from '../projection-files.js'
import type { PandocAstBudget } from '../pandoc/types.js'

export async function resolveChapterFiles(
  chapters: PreparedChapter[],
  scope: WriterScope,
  occurrenceBudget: PandocAstBudget,
  remaining: number,
  slots: number,
  locate: (id: string | null) => void
): Promise<VerifiedWriterFiles> {
  const { signal, accounting } = scope

  const shared = new Map<string, Uint8Array<ArrayBuffer>>()
  const paths = new Map<string, string>(),
    media = []
  for (const ch of chapters) {
    locate(ch.receipt.id)
    const { projection, derivatives, generation } = ch.qualified
    const local = await projectionFiles(
      projection.resources,
      ch.host,
      generation,
      scope.format,
      remaining,
      slots,
      signal,
      scope.writerInput,
      accounting,
      scope.verification,
      derivatives,
      shared,
      { maxBytes: occurrenceBudget.maxInputBytes - ch.astBytes, maxFiles: occurrenceBudget.maxFiles }
    )
    for (const file of Object.values(local.files)) {
      remaining -= file.length
      slots--
    }
    for (const [path, name] of local.paths) paths.set(ch.prefix + path, name)
    for (const m of local.media) media.push(m)
    ch.media = local.media
    ch.receipt.reads = ch.host.observations
    ch.host.assertValid()
  }
  locate(null)
  return { paths, media, files: Object.fromEntries(shared) }
}
