import { RetainedDerivatives } from '../projection-images.js'
import { resolveChapterFiles } from './media.js'
import type { AssemblySource, AssemblyLimits } from '../assembly.js'
import type { IdmlClient, ResponseLease } from '../client.js'
import { isContract, type Output } from '../generated/contracts.js'
import { effectiveBudget, measureJson, snapshotJson, chargeSnapshot } from '../pandoc/budget.js'
import { failure, PandocError } from '../pandoc/error.js'
import type { PandocAstPort } from '../pandoc/port.js'
import { countIssues, describeComposition, eligibilityBinding } from './receipt.js'
import { admitWriterContent, withPreparedWriter, type WriterSource } from '../projection.js'
import type { RuntimeLease } from '../runtime-accounting.js'
import { compositionLimits, invalid, limit } from './budget.js'
import { prepareChapter, type PreparedChapter } from './chapter.js'
import { captureRequest } from './request.js'
import type { ObservedHost } from './resources.js'
import type {
  ComposedArtifact,
  ComposeOptions,
  CompositionPreparation,
  CompositionEligibility,
  CompositionIssue,
  CompositionRequest,
} from './types.js'

export type * from './types.js'
const strictCodes = new Set([
  'link-removed-mapping-removed-target',
  'link-removed-excluded-target',
  'link-removed-page-destination',
  'link-removed-source-document',
  'link-removed-non-portable-target',
  'link-removed-unresolved-target',
  'link-without-text',
  'link-page-number-text',
])

function blocksExport(issue: CompositionIssue) {
  return issue.kind === 'blocker' || issue.kind === 'correction'
}

export class CompositionError extends PandocError {
  constructor(readonly issues: CompositionIssue[]) {
    super({ ...(issues.find(blocksExport) ?? issues[0]).diagnostic, severity: 'error' })
    this.name = 'CompositionError'
  }
}
function diagnostic(error: unknown): Output.Diagnostic {
  if (error instanceof PandocError) return error.diagnostic
  if (isContract('Diagnostic', error)) return { ...error, part: error.part ?? null, locator: error.locator ?? null }
  return failure(
    'conversion_failed',
    'pandoc.export',
    error instanceof Error ? error.message : 'Composition preparation failed'
  ).diagnostic
}

async function run(
  client: IdmlClient,
  request: CompositionRequest,
  suppliedPort: PandocAstPort,
  options: ComposeOptions,
  write: boolean
): Promise<ComposedArtifact | CompositionEligibility> {
  const {
    accounting,
    signal = new AbortController().signal,
    expectedBinding,
    retainArtifact,
    imageConversion,
  } = options
  signal.throwIfAborted()
  const owner = accounting?.reserve({})
  const sources: AssemblySource[] = [],
    responses: ResponseLease[] = [],
    observers: ObservedHost[] = []
  const issues: CompositionIssue[] = []
  const started = performance.now()
  const cost = { occurrencesPrepared: 0, sourceBytes: 0, resourceReadBytes: 0, elapsedMs: 0 }
  let outputBudget: ComposeOptions['budget'] | undefined
  let occurrenceId: string | null = null
  let published: RuntimeLease | undefined
  let transferred = false
  try {
    try {
      const portBudget = suppliedPort.budget
      const budget = effectiveBudget(options.budget, portBudget && effectiveBudget(portBudget))
      outputBudget = { ...budget, maxInputBytes: budget.maxOutputBytes }
      const port: PandocAstPort = {
        budget,
        exportAst: suppliedPort.exportAst.bind(suppliedPort),
        convertMathMl: suppliedPort.convertMathMl.bind(suppliedPort),
        dispose: suppliedPort.dispose.bind(suppliedPort),
      }
      const occurrenceBudget = effectiveBudget(options.occurrenceBudget ?? budget, budget)
      const limits = compositionLimits(options.compositionLimits, budget)
      const suppliedAssembly = options.assemblyLimits ?? client.limits
      const assembly: AssemblyLimits | undefined = suppliedAssembly && { ...suppliedAssembly }
      const { maxAssemblyBytes, ...native } = assembly ?? {}
      if (
        assembly &&
        (!isContract('Limits', native) ||
          (maxAssemblyBytes !== undefined && (!Number.isSafeInteger(maxAssemblyBytes) || maxAssemblyBytes <= 0)))
      )
        throw invalid('Invalid composition assembly limits')
      const nativeLimits = isContract('Limits', native) ? native : undefined
      const input = captureRequest(request, budget, limits, assembly, owner, (id) => {
        occurrenceId = id
      })
      const imageRecipe = input.imageConversion ?? (imageConversion ? 'tiff-to-png-v1' : null)
      let imageLimits: CompositionPreparation['imageLimits'] = imageConversion?.limits ?? null
      if (imageLimits && imageRecipe === 'tiff-to-png-v1') {
        const { maxPsdLayers: _maxPsdLayers, ...tiffLimits } = imageLimits
        imageLimits = tiffLimits
      }
      const writerLimits = suppliedPort.executionLimits ?? null
      const preparation: CompositionPreparation = {
        compositionLimits: limits,
        occurrenceBudget,
        idmlHeapBytes: client.maxHeapBytes ?? null,
        sharedBytes: accounting?.maxBytes ?? null,
        writerLimits: snapshotJson(writerLimits, budget, chargeSnapshot(owner)).snapshot as typeof writerLimits,
        imageLimits: snapshotJson(imageLimits, budget, chargeSnapshot(owner)).snapshot as typeof imageLimits,
        imageRecipe,
      }
      let sourceLeft = limits.maxSourceBytes,
        readLeft = limits.maxResourceReadBytes
      const spendSource = (n: number) => {
        if (n > sourceLeft) throw limit('Aggregate composition source bytes exceeded')
        sourceLeft -= n
        cost.sourceBytes += n
      }
      const spendRead = (n: number) => {
        if (n > readLeft) throw limit('Aggregate composition resource reads exceeded')
        readLeft -= n
      }
      const chapters: PreparedChapter[] = []
      const astLeft = { bytes: budget.maxInputBytes, nodes: budget.maxNodes }
      let preparedBytes = budget.maxInputBytes,
        preparedNodes = budget.maxNodes
      const receiptBudget = { ...budget, maxInputBytes: budget.maxOutputBytes }
      const boundImages = imageConversion && {
        convert: imageConversion.convert.bind(imageConversion),
        dispose: imageConversion.dispose.bind(imageConversion),
      }
      const result = await withPreparedWriter(
        input,
        port,
        {
          budget,
          signal,
          accounting,
          referenceDoc: input.referenceDoc,
          markdownMediaDirectory: input.directory,
          retainArtifact: (lease) => {
            published = lease
          },
        },
        async (scope) => {
          const derivatives = new RetainedDerivatives(
            budget.maxInputBytes - scope.referenceBytes,
            budget.maxFiles - (scope.referenceBytes ? 1 : 0)
          )
          const blocks: unknown[] = []
          let resourceCount = 0
          for (let p = 0; p < input.chapters.length; p++) {
            occurrenceId = input.chapters[p].id
            signal.throwIfAborted()
            const chapter = await prepareChapter(p, {
              client,
              port,
              input,
              scope,
              budget: occurrenceBudget,
              assemblies: sources,
              observers,
              responses,
              spendSource,
              spendRead,
              countRead: (n) => {
                cost.resourceReadBytes += n
              },
              astLeft,
              nativeLimits,
              images: boundImages,
              imageRecipe,
              derivatives,
            })
            const { projection } = chapter.qualified
            // Native limits govern each response. Separately bound their aggregate retained
            // graph, even when an injected client does not implement response accounting.
            measureJson(projection, { ...budget, maxInputBytes: preparedBytes, maxNodes: preparedNodes }, (b, n) => {
              preparedBytes -= b
              preparedNodes -= n
              owner?.grow('composition retained qualification and indexes', 2 * b + 128 * n)
            })
            cost.occurrencesPrepared++
            chapters.push(chapter)
            for (const block of chapter.blocks) blocks.push(block)
            resourceCount += projection.resources.length
            for (const d of chapter.receipt.diagnostics) {
              const kind =
                d.severity === 'error'
                  ? 'blocker'
                  : input.referencePolicy === 'strict' && strictCodes.has(d.code)
                    ? 'correction'
                    : d.severity
              issues.push({ kind, occurrenceId, diagnostic: d })
            }
            admitWriterContent(scope.format, projection.receipt.paragraphs, projection.capabilities)
          }
          occurrenceId = null
          const metadata: WriterSource['metadata'] = {},
            meta: Record<string, unknown> = {}
          for (const [key, value] of Object.entries(input.metadata)) {
            metadata[key] = { kind: 'MetaString', value }
            meta[key] = { t: 'MetaString', c: value }
          }
          return {
            ast: { 'pandoc-api-version': [1, 23, 1, 1], blocks, meta },
            metadata,
            paragraphs: [],
            capabilities: [],
            resourceCount,
            resolveFiles: (remaining, slots) =>
              resolveChapterFiles(chapters, scope, occurrenceBudget, remaining, slots, (id) => {
                occurrenceId = id
              }),
          }
        },
        async (ready) => {
          if (issues.some(blocksExport)) throw new CompositionError(issues)
          const evidence = { chapters, input, issues, preparation, budget, receiptBudget, accounting }
          const binding = await eligibilityBinding(evidence, ready.receiptOptions, !!boundImages, assembly)
          signal.throwIfAborted()
          if (expectedBinding !== undefined && expectedBinding !== binding)
            throw failure(
              'composition-binding-mismatch',
              'pandoc.validate',
              'Composition inputs differ from the checked binding'
            )
          if (!write) {
            cost.elapsedMs = performance.now() - started
            const checked: CompositionEligibility = {
              exportable: true,
              binding,
              issues,
              cost,
              counts: countIssues(issues),
            }
            measureJson(checked, receiptBudget, (b, n) =>
              owner?.grow('composition eligibility result', 2 * b + 128 * n)
            )
            return checked
          }
          const artifact = await ready.write((writer) => describeComposition(evidence, binding, writer))
          return { ...artifact, format: input.format }
        },
        'composed',
        input.styles
      )
      return result
    } catch (error) {
      signal.throwIfAborted()
      const details =
        error instanceof CompositionError
          ? error.issues
          : [...issues, { kind: 'blocker' as const, occurrenceId, diagnostic: diagnostic(error) }]
      cost.elapsedMs = performance.now() - started
      let bounded = details
      try {
        if (outputBudget) measureJson(details, outputBudget, () => {})
      } catch {
        bounded = [
          {
            kind: 'blocker',
            occurrenceId: null,
            diagnostic: limit('Composition diagnostics exceed the result budget').diagnostic,
          },
        ]
      }
      if (write) throw new CompositionError(bounded)
      return { exportable: false, binding: null, issues: bounded, cost, counts: countIssues(bounded) }
    } finally {
      for (const response of responses) response.release()
      for (const source of sources) source.dispose()
      await Promise.all([...sources.map((s) => s.whenReadsSettled()), ...observers.map((h) => h.settle())])
      owner?.release()
      signal.throwIfAborted()
      if (published && retainArtifact) {
        retainArtifact(published)
        signal.throwIfAborted()
        transferred = true
      }
    }
  } finally {
    owner?.release()
    if (!transferred) published?.release()
  }
}

export function composeDocument(
  client: IdmlClient,
  request: CompositionRequest,
  port: PandocAstPort,
  options: ComposeOptions
): Promise<ComposedArtifact> {
  return run(client, request, port, options, true) as Promise<ComposedArtifact>
}
export function checkComposition(
  client: IdmlClient,
  request: CompositionRequest,
  port: PandocAstPort,
  options: ComposeOptions
): Promise<CompositionEligibility> {
  return run(client, request, port, options, false) as Promise<CompositionEligibility>
}
