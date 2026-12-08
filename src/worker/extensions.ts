import {
  isContract, type AdditionalSource, type CompatibilityOptions, type CompoundId, type EditorialDocument, type EngineResult,
  type Handle, type Limits, type ModifyRequest, type OperationOutput, type PhaseChanges, type PhaseDocument,
  type StageRef, type TransformParameters, type WasmEngine, type WorkspaceBoundary, type WorkspaceDecision, type WorkspacePolicy,
} from '../generated/contracts.js'
import { validArguments } from '../generated/validation.js'
import { failure, type Operation, type SdkOutput } from './protocol.js'
import { operationBoundary, type ResourceRelay } from './resources.js'
import type { NativeResponses } from '../wasm/response.js'
import { StageOwnership } from './stages.js'

export interface ModuleInput { parameters?: TransformParameters, sources?: AdditionalSource[] }
export type ModuleInputs = Record<string, ModuleInput>
export interface ModuleConfig extends ModuleInput { name: string, version: string }
type Phase = PhaseDocument['data']['phase']
type MaybePromise<T> = T | Promise<T>
type Config = Required<ModuleConfig>
export type TrustedModule = ModuleConfig & (
  | { phase: Phase, transform(document: PhaseDocument, config: Config): MaybePromise<PhaseChanges> }
  | { phase: 'modify', transform(document: PhaseDocument, config: Config, request: ModifyRequest): MaybePromise<PhaseChanges> }
  | { phase: 'beforeWorkspaceFilter', transform(boundary: WorkspaceBoundary, config: Config): MaybePromise<WorkspacePolicy> }
)
export interface ExtensionReceipt extends Config { phase: TrustedModule['phase'], order: number }

function unwrap<T>(result: EngineResult<T>) {
  if ('error' in result) throw result.error
  return result
}
function invoke(engine: WasmEngine, operation: Operation, args: unknown[]) {
  const call = engine[operation] as (...args: unknown[]) => EngineResult<unknown>
  return unwrap(call(...args))
}
type Progress = (phase: string) => Promise<void>
const afterPhase: Partial<Record<Operation, Phase>> = {
  buildCompound: 'compound', buildSorted: 'sorted', buildSortedWithWorkspace: 'sorted',
  toTagged: 'tagged', toHub: 'hub', buildEditorial: 'editorial',
}
function configFor(module: TrustedModule, inputs?: ModuleInputs): Config {
  const override = inputs && Object.hasOwn(inputs, module.name) ? inputs[module.name] : undefined
  const parameters = override?.parameters ?? module.parameters ?? {}
  const sources = override?.sources ?? module.sources ?? []
  if (!isContract('TransformParameters', parameters) || !Array.isArray(sources)
      || !sources.every(source => isContract('AdditionalSource', source))) {
    throw failure('invalid_extension', 'Invalid module parameters or additional sources', 'extensions')
  }
  return { name: module.name, version: module.version, parameters, sources }
}

export class PhaseModules {
  private modules: TrustedModule[]
  private stages = new StageOwnership()
  private budgets = new Map<number, number>()
  constructor(modules: readonly TrustedModule[]) {
    const names = new Set<string>()
    this.modules = modules.map(module => {
      if (!module.name?.trim() || !module.version?.trim() || names.has(module.name) || typeof module.transform !== 'function'
          || !['compound', 'sorted', 'tagged', 'hub', 'editorial', 'modify', 'beforeWorkspaceFilter'].includes(module.phase)) {
        throw failure('invalid_extension', 'Expected a unique named and versioned Worker module', 'extensions')
      }
      names.add(module.name)
      return { ...module, ...structuredClone(configFor(module)) }
    })
  }

  async execute(engine: WasmEngine, operation: Operation, args: unknown[], progress: Progress, inputs?: ModuleInputs, relay?: ResourceRelay, responses?: NativeResponses): Promise<SdkOutput<unknown>> {
    const receipts: ExtensionReceipt[] = []
    const stagePhase = afterPhase[operation]
    const sorting = operation === 'buildSorted' || operation === 'buildSortedWithWorkspace'
    const selected = this.modules.filter(m => m.phase === stagePhase || (sorting && m.phase === 'beforeWorkspaceFilter')
      || (operation === 'modify' && m.phase === 'modify'))
    if (inputs && Object.keys(inputs).some(name => !selected.some(m => m.name === name))) {
      throw failure('invalid_extension', 'No registered module for these inputs at this boundary', 'extensions')
    }
    const budget = this.budgets.get((args[0] as Handle)?.session) ?? 0
    let remaining = budget
    const withReceipts = (output: OperationOutput<unknown>) => receipts.length ? { ...output, extensions: receipts } : output

    async function runModule<T>(module: TrustedModule, transform: (config: Config) => MaybePromise<T>) {
      const config = configFor(module, inputs)
      const receipt = { ...config, phase: module.phase, order: receipts.length + 1 }
      // Reject obviously oversized strings before serializing, then charge exact UTF-8.
      let lowerBound = 0
      const json = JSON.stringify(receipt, (key, value) => {
        lowerBound += key.length + (typeof value === 'string' ? value.length : 1)
        if (lowerBound > remaining) throw failure('limit_exceeded', 'Extension receipt exceeds document budget', 'extensions')
        return value
      })
      remaining -= new Blob([json]).size + (receipts.length ? 1 : 2)
      if (remaining < 0) throw failure('limit_exceeded', 'Extension receipt exceeds document budget', 'extensions')
      await progress('extension/' + module.name)
      try {
        const value = await transform(structuredClone(config))
        receipts.push(receipt)
        return value
      } catch (cause) {
        throw failure('extension_failed', module.name + ': ' + String(cause), 'extensions')
      }
    }

    async function patchChain(root: StageRef, phase: Phase | 'modify') {
      let stage = root
      const retire = responses?.checkpoint()
      for (const module of selected) {
        if (module.phase !== phase) continue
        await progress('phaseDocument')
        const doc = unwrap(engine.phaseDocument(stage)).value
        const { schemaVersion, generation } = doc
        const patch = await runModule(module, config => module.phase === 'modify'
          ? module.transform(doc, config, structuredClone(args[1] as ModifyRequest)) : module.transform(doc, config))
        await progress('applyPhasePatch')
        stage = unwrap(engine.applyPhasePatch(stage, { stage, schemaVersion, generation, patch })).value
        retire?.(stage)
      }
      return stage
    }

    async function native(op: Operation, params: unknown[], input?: NativeResponses) {
      const call = () => input ? input.withJsonInput(params, captured => invoke(engine, op, captured)) : invoke(engine, op, params)
      if (!relay) return call()
      const boundary = operationBoundary(op, params)
      return relay.run(boundary?.[0], boundary?.[1], call)
    }
    if (operation !== 'open' && !validArguments(operation, args)) throw failure('invalid_contract', 'Invalid arguments for ' + operation)
    if (operation === 'modify' && selected.length) {
      await progress('forkCompound')
      const branch = unwrap(engine.forkCompound(args[0] as CompoundId)).value
      const root = { kind: 'compound', id: branch } as const
      try {
        const stage = await patchChain(root, 'modify')
        const request = args[1] as ModifyRequest
        const reserved = request.reservedArtifactBytes ?? 0
        if (reserved > remaining) throw failure('limit_exceeded', 'Reserved modify artifacts exceed document budget', 'extensions')
        // Rust accounts for metadata, report, archive and secondary artifacts in the remaining space.
        const effective = { ...request, reservedArtifactBytes: reserved + (budget - remaining) }
        await progress('modify')
        return withReceipts(await native('modify', [stage.id, effective]))
      } finally {
        // A terminated Worker drops the entire instance. Normal completion/errors drop this branch.
        unwrap(engine.releaseStage(root))
      }
    }

    let nativeOperation = operation
    let nativeArgs = args
    const workspace = selected.filter(m => m.phase === 'beforeWorkspaceFilter')
    const retireWorkspace = workspace.length ? responses?.checkpoint() : undefined
    if (workspace.length) {
      const [compound, options, initial] = args as [CompoundId, CompatibilityOptions, WorkspacePolicy?]
      await progress('beforeWorkspaceFilter')
      const boundary = unwrap(engine.beforeWorkspaceFilter(compound, options)).value
      let combined = initial
      if (!combined) {
        await progress('compoundWorkspacePolicy')
        combined = unwrap(engine.compoundWorkspacePolicy(compound)).value
      }
      for (const module of workspace) {
        const policy = await runModule(module, async config => {
          const release = responses?.checkpoint()
          if (responses) responses.live += responses.clone(boundary)
          try { return await module.transform(structuredClone(boundary), config) }
          finally { release?.() }
        })
        responses?.retain(policy)
        if (!isContract('WorkspacePolicy', policy)) throw failure('invalid_extension', 'Invalid workspace policy', 'extensions')
        if (combined.compound.session !== policy.compound.session || combined.compound.slot !== policy.compound.slot
            || combined.generation !== policy.generation) {
          throw failure('stale_workspace_policy', 'Workspace modules target different generations', 'extensions')
        }
        responses?.retain(combined)
        const previous: WorkspaceDecision[] = combined.decisions
        const additional = policy.decisions
        const previousCount = previous.length, additionalCount = additional.length
        const count = previousCount + additionalCount
        responses?.admitArrayReplacement(combined, count)
        const decisions = new Array<WorkspaceDecision>(count)
        for (let i = 0; i < previousCount; i++) decisions[i] = previous[i]
        for (let i = 0; i < additionalCount; i++) decisions[previousCount + i] = additional[i]
        combined = { ...combined, decisions }
        retireWorkspace?.(boundary, combined)
      }
      retireWorkspace?.(combined)
      nativeOperation = 'buildSortedWithWorkspace'
      nativeArgs = [compound, options, combined]
    }
    if (operation === 'releaseStage') nativeArgs = [this.stages.releaseRoot(args[0] as StageRef)]
    await progress(nativeOperation)
    const output = await native(nativeOperation, nativeArgs, workspace.length ? responses : undefined)
    retireWorkspace?.(output)
    if (!this.modules.length) return output
    if (operation === 'open') this.budgets.set((output.value as Handle).session, (args[2] as Limits).maxArtifactBytes)
    if (operation === 'release') {
      const session = (args[0] as Handle).session
      this.stages.close(session)
      this.budgets.delete(session)
    }
    if (operation === 'releaseStage') this.stages.forget(args[0] as StageRef)
    if (operation === 'editorialDocument') {
      this.stages.observeEditorial(args[0] as Handle, (output.value as EditorialDocument).resolved.workspace.compound)
    }
    if (operation === 'phaseDocument') {
      const doc = output.value as PhaseDocument
      if (doc.data.phase === 'editorial') this.stages.observeEditorial(doc.stage.id, doc.data.document.resolved.workspace.compound)
    }
    if (operation === 'applyPhasePatch') {
      const stage = output.value as StageRef
      this.stages.record(stage.id, (args[0] as StageRef).id, stage)
    }
    if (stagePhase || operation === 'forkCompound') {
      // The generated operation result supplies the matching opaque handle.
      const root = { kind: stagePhase ?? 'compound', id: output.value } as StageRef
      try {
        const stage = stagePhase ? await patchChain(root, stagePhase) : root
        this.stages.record(stage.id, args[0] as Handle, root)
        return withReceipts({ ...output, value: stage.id })
      } catch (error) {
        unwrap(engine.releaseStage(root))
        throw error
      }
    }
    return withReceipts(output)
  }
}
