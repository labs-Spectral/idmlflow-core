import type {
  ArtifactRequest, CompatibilityOptions, CompoundId, DocBookOptions, DocumentId, EditorialId, EditorialProfile,
  FontMap, HubId, MappedId, MappingProfile, MappingRequest, MathSupplement, ModifyRequest, OperationSpec, PreparationId,
  ProjectionTarget, ResourceNeed, StageRef, StyleExportRequest, TaggedId,
} from '../generated/contracts.js'
import { isContract } from '../generated/contracts.js'
import { failure, type Operation } from './protocol.js'

type Boundary = [StageRef, OperationSpec]
/** Marshal the exact arguments of a validated native invocation, including a patched modify stage. */
export function operationBoundary(op: Operation, [id, arg, extra]: unknown[]): Boundary | undefined {
  switch (op) {
    case 'buildEditorial': return [{ kind: 'document', id: id as DocumentId }, { operation: op, profile: arg as EditorialProfile }]
    case 'applyMappingWith': return [{ kind: 'editorial', id: id as EditorialId }, { operation: op, request: arg as MappingRequest }]
    case 'applyMapping': return [{ kind: 'editorial', id: id as EditorialId }, { operation: op, profile: arg as MappingProfile }]
    case 'preparePandoc': return [{ kind: 'mapped', id: id as MappedId }, { operation: op, target: arg as ProjectionTarget }]
    case 'toPandoc': return [{ kind: 'preparation', id: id as PreparationId }, { operation: op, supplements: arg as MathSupplement[] }]
    case 'toHub':
    case 'projectHubProperties': return [{ kind: 'tagged', id: id as TaggedId }, { operation: op, options: arg as CompatibilityOptions }]
    case 'projectHubPropertiesWithFontmaps': return [{ kind: 'tagged', id: id as TaggedId },
      { operation: op, options: arg as CompatibilityOptions, fontmaps: extra as FontMap[] }]
    case 'toDocBook': return [{ kind: 'hub', id: id as HubId }, { operation: op, options: arg as DocBookOptions }]
    case 'styles': return [{ kind: 'hub', id: id as HubId }, { operation: op, request: arg as StyleExportRequest }]
    case 'modify': return [{ kind: 'compound', id: id as CompoundId }, { operation: op, request: arg as ModifyRequest }]
    case 'artifacts': return [id as StageRef, { operation: op, request: arg as ArtifactRequest }]
  }
}

interface ResourceCalls {
  checkpoint?(): () => void
  preflight(stage: StageRef, spec: OperationSpec): ResourceNeed[]
  read(need: ResourceNeed): Promise<Uint8Array>
  supply(document: DocumentId, need: ResourceNeed, bytes: Uint8Array): void
  consumed?(): void | Promise<void>
  evict(ids: string[]): void
}

/** Lives inside one reserved Worker invocation. Temporary supplies are evicted on every exit. */
export class ResourceRelay {
  constructor(private readonly document: DocumentId, private readonly limit: number, private readonly calls: ResourceCalls) {}
  async run<T>(stage: StageRef | undefined, spec: OperationSpec | undefined, invoke: () => T): Promise<T> {
    const supplied = new Set<string>()
    const satisfy = async (needs: ResourceNeed[]) => {
      if (needs.length > this.limit) throw failure('limit_exceeded', 'Resource request count exceeded', 'resources')
      const pending = new Map<string, ResourceNeed>()
      for (const need of needs) {
        if (!supplied.has(need.resourceId)) pending.set(need.resourceId, need)
      }
      if (!pending.size) throw failure('resource_no_progress', 'Engine repeated satisfied resource needs', 'resources')
      if (pending.size > this.limit - supplied.size) throw failure('limit_exceeded', 'Resource request count exceeded', 'resources')
      for (const need of pending.values()) {
        const bytes = await this.calls.read(need)
        try { this.calls.supply(this.document, need, bytes) }
        finally { await this.calls.consumed?.() }
        supplied.add(need.resourceId)
      }
    }
    try {
      if (stage && spec) {
        const release = this.calls.checkpoint?.()
        const needs = this.calls.preflight(stage, spec)
        if (needs.length) await satisfy(needs)
        release?.()
      }
      for (;;) {
        const release = this.calls.checkpoint?.()
        try { return invoke() }
        catch (error) {
          if (!isContract('RequiredResources', error)) throw error
          await satisfy(error.needs)
          release?.()
        }
      }
    } finally {
      if (supplied.size) {
        try { this.calls.evict([...supplied]) }
        catch { throw new Error('Unable to evict temporary resources from Worker') }
      }
    }
  }
}
