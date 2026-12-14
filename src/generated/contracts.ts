// Generated from the Rust serde contracts. Run pnpm generate:contracts.

declare const handleKind: unique symbol

export interface AdditionalSource {
  name: string
  xml: string
}

export type ArtifactKind =
  | 'compoundXml'
  | 'sortedXml'
  | 'sortedPreview'
  | 'taggedXml'
  | 'hubXml'
  | 'hubWithoutSrcpath'
  | 'hubText'
  | 'docBookXml'
  | 'statistics'
  | 'media'
  | 'css'
  | 'ods'
  | 'templateJson'
  | 'coverageReport'
  | 'idml'
  | 'modifyReport'
  | 'transformArtifact'

export interface ArtifactRequest {
  outputs: ArtifactKind[]
  sourceContext?: SourceContext
  /**
   * A UTC RFC 3339 instant, applied only to Statistics.
   */
  statisticsInstant?: string | null
}

/**
 * Paths in an assembly manifest are relative to the selected container root.
 */
export interface AssemblyManifest {
  documentPath: string
  entries: ResourceEntry[]
}

export interface CompatibilityOptions {
  entrypoint?: string
  overrides?: {
    [k: string]: unknown
  }
}

export type CompoundEdit =
  | {
      op: 'setContent'
      source: SourceRef
      text: string
    }
  | {
      op: 'setPartReference'
      source: SourceRef
      src: string
    }

export type CompoundId = Handle & { readonly [handleKind]: "CompoundId" }

export interface DefinitionRelation {
  definitions: SafeInteger[]
  editorial: EditorialId
  term: SafeInteger
}

export interface Diagnostic {
  code: string
  locator?: Locator | null
  message: string
  part?: string | null
  phase: string
  severity: Severity
}

/**
 * DocBook conversion settings with defaults independent of host environment variables.
 */
export interface DocBookOptions {
  ignoreOverrides?: boolean
  linebreaks?: boolean
  media?: string
  raster?: string | null
  thinSpaces?: boolean
  typography?: boolean
  vector?: string | null
}

export type DocumentId = Handle & { readonly [handleKind]: "DocumentId" }

export type EditorialId = Handle & { readonly [handleKind]: "EditorialId" }

/**
 * Editorial profile v1 keeps the P001 workspace, tagging and embedded resource baseline.
 */
export interface EditorialProfile {
  includeMixedLayerStories?: boolean
  includeOffWorkspace?: boolean
  keepSourceTagging?: boolean
  profileVersion?: number
}

export type EquationContent =
  | {
      kind: 'embeddedWmf'
      value: number[]
    }
  | {
      kind: 'mathTools'
      value: string
    }

export interface EquationInput {
  content: EquationContent
  limits: Limits
  source: SourceRef
}

export interface FontMap {
  uri: string
  xml: string
}

export type GeneratedNumberPolicy = ('preserve' | 'omit') | 'materialize'

export interface Handle {
  session: SafeInteger
  slot: SafeInteger
}

export type HubId = Handle & { readonly [handleKind]: "HubId" }

export type IdmlSpacePolicy = 'indesign-thin-to-nnbsp-v1' | 'preserve'

export type ImageConversionPolicy = 'tiff-to-png-v1' | 'psd-to-png-v1' | 'tiff-and-psd-to-png-v1'

export type ImageConversionRecipe = 'tiff-to-png-v1' | 'psd-to-png-v1'

/**
 * A host refusal for a live image derivative request. It never qualifies image bytes.
 */
export interface ImageDerivativeRefusal {
  generation: SafeInteger
  index: SafeInteger
  modelHash: string
  preparation: PreparationId
  profileHash: string
  reason: ImageDerivativeRefusalReason
  sourceSha256: string
}

export type ImageDerivativeRefusalReason = 'decode' | 'budget' | 'timeout' | 'profile'

/**
 * Caller-supplied provenance and PNG. Native validation checks structure and identity.
 * The host is responsible for verifying and executing the pinned codec.
 */
export interface ImageDerivativeSupplement {
  assetSha256: string
  converter: string
  converterVersion: string
  generation: SafeInteger
  index: SafeInteger
  modelHash: string
  outputSha256: string
  pngBase64: string
  preparation: PreparationId
  profileHash: string
  recipe: ImageConversionRecipe
  sourceSha256: string
}

export interface InspectOptions {
  compatibility?: CompatibilityOptions
}

export interface Limits {
  maxArtifactBytes: PositiveLimit
  maxEntries: PositiveLimit
  maxExpandedBytes: PositiveLimit
  maxMediaCacheBytes: PositiveLimit
  maxPackageBytes: PositiveLimit
  maxPartBytes: PositiveLimit
  maxXmlDepth: PositiveLimit
  maxXmlNodes: PositiveLimit
  maxXmlTextBytes: PositiveLimit
}

export interface Locator {
  column: SafeInteger
  line: SafeInteger
  unit: OffsetUnit
}

export type MappedId = Handle & { readonly [handleKind]: "MappedId" }

export interface MappingProfile {
  idmlSpacePolicy?: IdmlSpacePolicy & string
  name?: string
  profileVersion?: number
  roles?: string[]
  rules?: MappingRule[]
  softHyphenPolicy?: SoftHyphenPolicy & string
}

export interface MappingRequest {
  profile: MappingProfile
  references: ReferencePolicy
}

export interface MappingRule {
  /**
   * Reusable policy for this named paragraph style. Actual losses belong to the receipt.
   */
  generatedNumberPolicy?: GeneratedNumberPolicy & string
  roles?: string[]
  source: QualifiedStyle
  target: MappingTarget
}

export type MappingTarget =
  | {
      kind: 'Neutral'
    }
  | {
      kind: 'Delete'
    }
  | {
      kind: 'Plain'
    }
  | {
      kind: 'Para'
    }
  | {
      kind: 'Header'
      level: number
    }
  | {
      kind: 'BlockQuote'
    }
  | {
      kind: 'NativeList'
    }
  | {
      kind: 'OrderedList'
    }
  | {
      kind: 'BulletList'
    }
  | {
      definitionRole: string
      kind: 'DefinitionList'
      termRole: string
    }
  | {
      kind: 'LineBlock'
    }
  | {
      kind: 'CodeBlock'
    }
  | {
      kind: 'HorizontalRule'
    }
  | {
      kind: 'Div'
    }
  | {
      kind: 'Table'
    }
  | {
      kind: 'Figure'
    }
  | {
      adapterVersion: string
      format: string
      kind: 'RawBlock'
    }
  | {
      kind: 'Str'
    }
  | {
      kind: 'Space'
    }
  | {
      kind: 'SoftBreak'
    }
  | {
      kind: 'LineBreak'
    }
  | {
      kind: 'Emph'
    }
  | {
      kind: 'Strong'
    }
  | {
      kind: 'Underline'
    }
  | {
      kind: 'Strikeout'
    }
  | {
      kind: 'Superscript'
    }
  | {
      kind: 'Subscript'
    }
  | {
      kind: 'SmallCaps'
    }
  | {
      kind: 'Quoted'
      quoteType: QuoteType
    }
  | {
      kind: 'Code'
    }
  | {
      kind: 'Math'
    }
  | {
      kind: 'Link'
    }
  | {
      kind: 'Image'
    }
  | {
      kind: 'Note'
    }
  | {
      citationAttribute: string
      kind: 'Cite'
    }
  | {
      kind: 'Span'
    }
  | {
      adapterVersion: string
      format: string
      kind: 'RawInline'
    }

export type MathConversionStatus = 'qualified' | 'failed' | 'textFallback'

export type MathDisplay = 'inline' | 'block'

export interface MathOccurrence {
  boundary: SafeInteger
  index: SafeInteger
  mathmlHash: string
  mode: MathDisplay
  owner: SafeInteger
  placement: SafeInteger
  resolvedField?: SafeInteger | null
  source: SourceRef
}

export interface MathOptions {
  debug?: boolean
  emWidth?: string
  enWidth?: string
  hairWidth?: string
  mmlSpaceHandling?: MathSpaceHandling & string
  snapshots?: MathStage[]
  standardWidth?: string
  thinWidth?: string
  zeroWidth?: string
}

export type MathSpaceHandling = 'mspace' | 'char'

export type MathStage =
  | 'mtef-xml'
  | 'color-range'
  | 'xml2mml'
  | 'map-fonts'
  | 'handle-whitespace'
  | 'operator-elements'
  | 'combine-elements'
  | 'split-elements'
  | 'repair-subsup'
  | 'clean-up'

export interface MathSupplement {
  converter: string
  converterVersion: string
  diagnostics: Diagnostic[]
  generation: SafeInteger
  modelHash: string
  occurrence: MathOccurrence
  preparation: PreparationId
  profileHash: string
  status: MathConversionStatus
  tex: string
}

export type MediaPlaceholder =
  'missing' | 'ambiguous' | 'nonEmbeddable' | 'invalidData' | 'budget' | 'extractionDisabled'

export interface ModifyExport {
  disableImages?: boolean | null
  outputDirectory?: string
}

export interface ModifyRequest {
  export?: ModifyExport
  /**
   * Output budget already occupied by companion artifacts owned by the caller.
   */
  reservedArtifactBytes?: SafeInteger | null
  sources?: AdditionalSource[]
  transforms?: TransformCall[]
}

export type OffsetUnit = 'unicodeScalar'

/**
 * An index into this generation’s editorial paragraphs. Any retained numbered constituent
 * identifies its one logical generated number.
 */
export interface OmitGeneratedNumber {
  editorial: EditorialId
  paragraph: SafeInteger
}

/**
 * A bare manifest retains the historical document-relative namespace.
 */
export type OpenResources = ResourceEntry[] | AssemblyManifest

export type OperationSpec =
  | {
      operation: 'buildEditorial'
      profile: EditorialProfile
    }
  | {
      operation: 'applyMapping'
      profile: MappingProfile
    }
  | {
      operation: 'applyMappingWith'
      request: MappingRequest
    }
  | {
      operation: 'preparePandoc'
      target: ProjectionTarget
    }
  | {
      operation: 'toPandoc'
      supplements: MathSupplement[]
    }
  | {
      operation: 'projectHubProperties'
      options: CompatibilityOptions
    }
  | {
      fontmaps: FontMap[]
      operation: 'projectHubPropertiesWithFontmaps'
      options: CompatibilityOptions
    }
  | {
      operation: 'toHub'
      options: CompatibilityOptions
    }
  | {
      operation: 'toDocBook'
      options: DocBookOptions
    }
  | {
      operation: 'styles'
      request: StyleExportRequest
    }
  | {
      operation: 'artifacts'
      request: ArtifactRequest
    }
  | {
      operation: 'modify'
      request: ModifyRequest
    }

export type OverridePolicy = 'historicalHeuristics' | 'allProperties'

export interface ParagraphStyleEdit {
  placement: SafeInteger
  source: SourceRef
  style?: StyleKey | null
}

export type PhaseChanges =
  | {
      edits?: CompoundEdit[]
      phase: 'compound'
      workspace?: WorkspaceDecision[] | null
    }
  | {
      options: CompatibilityOptions
      phase: 'sorted'
      workspace: WorkspaceDecision[]
    }
  | {
      attributes: TaggedAttributeEdit[]
      phase: 'tagged'
    }
  | {
      language: string
      phase: 'hub'
    }
  | {
      paragraphStyles: ParagraphStyleEdit[]
      phase: 'editorial'
    }

export interface PhasePatch {
  generation: SafeInteger
  patch: PhaseChanges
  schemaVersion: number
  stage: StageRef
}

export type PositiveLimit = number

export type PreparationId = Handle & { readonly [handleKind]: "PreparationId" }

export type ProjectionFormat = 'ast' | 'markdown' | 'docx' | 'odt' | 'epub'

/**
 * Explicit metadata values. Rich values refer to retained editorial paragraphs of this generation.
 */
export type ProjectionMetadata =
  | {
      kind: 'MetaMap'
      value: {
        [k: string]: ProjectionMetadata
      }
    }
  | {
      kind: 'MetaList'
      value: ProjectionMetadata[]
    }
  | {
      kind: 'MetaBool'
      value: boolean
    }
  | {
      kind: 'MetaString'
      value: string
    }
  | {
      kind: 'MetaInlines'
      value: ProjectionParagraph
    }
  | {
      kind: 'MetaBlocks'
      value: ProjectionParagraph[]
    }

export interface ProjectionParagraph {
  editorial: EditorialId
  paragraph: SafeInteger
}

export interface ProjectionTarget {
  definitions?: DefinitionRelation[]
  format?: ProjectionFormat & string
  imageConversion?: ImageConversionPolicy | null
  metadata?: {
    [k: string]: ProjectionMetadata
  }
  omitNumbers?: OmitGeneratedNumber[]
  profileVersion?: number
  rawContracts?: RawContract[]
  /**
   * Shared manifests require placement evidence for the full member path.
   */
  requireQualifiedMediaPath?: boolean
  standalone?: boolean
  unavailableResources?: {
    [k: string]: MediaPlaceholder
  }
}

export interface QualifiedStyle {
  category: StyleCategory
  groupPath?: string[]
  name: string
}

export type QuoteType = 'SingleQuote' | 'DoubleQuote'

export interface RawContract {
  adapterVersion: string
  format: string
}

export type ReferencePolicy = 'keep-text' | 'strict'

export interface ResourceEntry {
  byteLength: SafeInteger
  relativePath: string
  resourceId: string
  sha256?: string | null
}

export type ResourceId = string

export type ResourceManifest = ResourceEntry[]

export type SafeInteger = number

export type Severity = 'info' | 'warning' | 'error'

export type SoftHyphenPolicy = 'preserve' | 'remove'

export type SortedId = Handle & { readonly [handleKind]: "SortedId" }

export interface SourceContext {
  archiveDirUri?: string | null
  basename?: string | null
}

export interface SourceRef {
  locator: Locator
  nativeId?: string | null
  part: string
}

export type StageRef =
  | {
      id: DocumentId
      kind: 'document'
    }
  | {
      id: CompoundId
      kind: 'compound'
    }
  | {
      id: SortedId
      kind: 'sorted'
    }
  | {
      id: TaggedId
      kind: 'tagged'
    }
  | {
      id: HubId
      kind: 'hub'
    }
  | {
      id: EditorialId
      kind: 'editorial'
    }
  | {
      id: MappedId
      kind: 'mapped'
    }
  | {
      id: PreparationId
      kind: 'preparation'
    }

export type StyleCategory = 'paragraph' | 'character' | 'object' | 'table' | 'cell'

export type StyleExportKind = 'css' | 'ods' | 'templateJson' | 'coverageReport'

export interface StyleExportRequest {
  mapping?: StyleMappingRule[]
  outputs: StyleExportKind[]
  overridePolicy?: OverridePolicy & string
  profileVersion: number
}

export interface StyleKey {
  category: StyleCategory
  nativeId: string
}

export interface StyleMappingRule {
  operation: StyleOperation
  selector: string
}

/**
 * Expert audit data, using the vocabulary of the historical mapping inspector.
 */
export interface StyleOperation {
  attrs?: {
    [k: string]: string
  }
  br?: boolean
  classes?: string
  delete?: boolean
  empty?: boolean
  level?: SafeInteger
  simplify?: boolean
  type?: string
  unwrap?: boolean
  wrap?: string
}

export interface SuppliedResource {
  byteLength: SafeInteger
  /**
   * Owned on entry. Host transfer ownership is resolved by the SDK before this call.
   */
  bytes: number[]
  generation: SafeInteger
  resourceId: string
}

export type TaggedAttribute = 'lang' | 'role'

export interface TaggedAttributeEdit {
  attribute: TaggedAttribute
  node: SafeInteger
  value: string
}

export type TaggedId = Handle & { readonly [handleKind]: "TaggedId" }

export interface TransformCall {
  name: string
  parameters?: {
    [k: string]: TransformParameter
  }
  version: string
}

export type TransformParameter = boolean | SafeInteger | string

export interface TransformParameters {
  [k: string]: TransformParameter
}

export interface WorkspaceDecision {
  onWorkspace: boolean
  source: SourceRef
}

export interface WorkspacePolicy {
  compound: CompoundId
  decisions: WorkspaceDecision[]
  generation: SafeInteger
}

export declare namespace Output {
  export interface Artifact {
    bytes: number[]
    kind: ArtifactKind
    mediaType: string
    name: string
    source: SourceRef | null
  }
  export type ArtifactKind =
    | 'compoundXml'
    | 'sortedXml'
    | 'sortedPreview'
    | 'taggedXml'
    | 'hubXml'
    | 'hubWithoutSrcpath'
    | 'hubText'
    | 'docBookXml'
    | 'statistics'
    | 'media'
    | 'css'
    | 'ods'
    | 'templateJson'
    | 'coverageReport'
    | 'idml'
    | 'modifyReport'
    | 'transformArtifact'
  export interface ArtifactSet {
    artifacts: Artifact[]
    diagnostics: Diagnostic[]
    effectiveOptions: EffectiveOptions
    mediaReferences?: DocBookMediaReference[]
    sourceHash: string
  }
  export interface BasedOn {
    reference: string
    resolved: StyleKey | null
    source: SourceRef
    valueType: string | null
  }
  export interface CalsColumn {
    colname: string
    colwidth: string
    source: SafeInteger
  }
  export interface CalsEntry {
    attributes: {
      [k: string]: string
    }
    content: SafeInteger[]
    source: SafeInteger
    taggedNode: SafeInteger
  }
  export interface CalsFileReference {
    fileref: string
    fragments: FileRefFragment[]
  }
  export interface CalsRow {
    attributes: {
      [k: string]: string
    }
    entries: CalsEntry[]
    number: SafeInteger
  }
  export interface CalsSection {
    name: string
    rows: CalsRow[]
  }
  export interface CalsTable {
    /**
     * References only. The resource phase determines availability and conversion.
     */
    alternativeFiles: CalsFileReference[]
    alternativeSpans: SafeInteger[]
    attributes: {
      [k: string]: string
    }
    cols: SafeInteger | null
    columns: CalsColumn[]
    /**
     * The first filename match emits an alt even if its second match yields no media children.
     */
    hasAlternative: boolean
    sections: CalsSection[]
    source: SafeInteger
    suppressedSpans: SafeInteger[]
    taggedNode: SafeInteger
  }
  export interface CompatibilityOptions {
    entrypoint: string
    overrides: {
      [k: string]: unknown
    }
  }
  /**
   * An assembled source view. The XML and native references remain in the document's source arenas.
   */
  export interface CompoundDocument {
    effectiveOptions: EffectiveOptions
    nodes: CompoundNode[]
    options: CompatibilityOptions
    parts: string[]
    sourceHash: string
  }
  export type CompoundId = Handle & { readonly [handleKind]: "CompoundId" }
  export interface CompoundNode {
    includedFrom: SourceRef | null
    /**
     * Parent in the compound, which can belong to a different part.
     */
    parent: SafeInteger | null
    /**
     * Index into `CompoundDocument::parts`.
     */
    part: SafeInteger
    /**
     * Index in that part's immutable XML arena.
     */
    sourceNode: SafeInteger
    sourcePath: string | null
    xmlBase: string | null
  }
  export interface ContentField {
    source: SourceRef
    text: string
  }
  /**
   * Half-open Unicode scalar offsets in one decoded XML text node or ResultText attribute.
   */
  export interface DecodedRange {
    end: SafeInteger
    start: SafeInteger
    unit: OffsetUnit
  }
  export interface DefinitionRelation {
    definitions: SafeInteger[]
    editorial: EditorialId
    term: SafeInteger
  }
  export interface Diagnostic {
    code: string
    locator: Locator | null
    message: string
    part: string | null
    phase: string
    severity: Severity
  }
  export interface DocBookMediaReference {
    /**
     * Exact returned media artifact with the original encoded bytes, when available.
     */
    assetName: string | null
    docbookReference: string
    hubReference: string
    imageId: string | null
    origin: MediaOrigin | null
    originalReference: string | null
    placeholder: MediaPlaceholder | null
    source: SourceRef | null
  }
  export type DocumentId = Handle & { readonly [handleKind]: "DocumentId" }
  export interface EditorialDocument {
    diagnostics: Diagnostic[]
    events: EditorialEvent[]
    /**
     * Native numbered occurrences removed during selection can make a later continuation uncertain.
     */
    excludedNumbering?: ExcludedNumbering[]
    media: EditorialMedia[]
    paragraphs: EditorialParagraph[]
    profile: EditorialProfile
    resolved: ResolvedSource
    /**
     * Ordered placements retained by this selection, including non-text relationships/resources.
     */
    selectedPlacements: SafeInteger[]
    styles: StyleDescription[]
    textDefaults: EditorialTextDefaults
    usedStyles: StyleKey[]
  }
  export interface EditorialEvent {
    /**
     * Individual edited Unicode scalar offsets in the decoded source node or attribute.
     */
    offsets: SafeInteger[]
    placement: SafeInteger | null
    reason: string
    resources: SafeInteger
    source: SourceRef
    textScalars: SafeInteger
  }
  export type EditorialId = Handle & { readonly [handleKind]: "EditorialId" }
  /**
   * Native media identity before format qualification, cache transfer or writer embedding.
   */
  export interface EditorialMedia {
    captionNode: SafeInteger | null
    graphicNode: SafeInteger
    matchedBy: MediaMatch | null
    origin: MediaOrigin | null
    originalReference: string | null
    placement: SafeInteger
    shapeNode: SafeInteger
    unavailable: MediaPlaceholder | null
  }
  export interface EditorialParagraph {
    /**
     * Physical caption in the compound, including an unwrapped XMLTag/caption.
     */
    captionNode: SafeInteger | null
    /**
     * Native paragraph-range placements contributing to this logical paragraph.
     */
    constituents: SafeInteger[]
    endBreak: boolean
    listProperties: {
      [k: string]: string
    }
    mathFields: SafeInteger[]
    placement: SafeInteger
    resolvedParagraph: SafeInteger | null
    runs: EditorialRun[]
    source: SourceRef
    sourceBreak: ParagraphBreak | null
    style: StyleKey | null
  }
  /**
   * Editorial profile v1 keeps the P001 workspace, tagging and embedded resource baseline.
   */
  export interface EditorialProfile {
    includeMixedLayerStories: boolean
    includeOffWorkspace: boolean
    keepSourceTagging: boolean
    profileVersion: number
  }
  export interface EditorialRun {
    kind: RunKind
    placement: SafeInteger
    range: DecodedRange | null
    /**
     * Source Unicode scalar offsets skipped by selection inside this run.
     */
    removedFeff: SafeInteger[]
    /**
     * Index into its native resolved paragraph's runs, including native nested provenance.
     */
    resolvedRun: SafeInteger | null
    source: SourceRef
    sourceNode: SafeInteger
    /**
     * Explicit, nested and native drop-cap named styles in application order.
     */
    styles: StyleKey[]
    technicalText: boolean
    text: string
  }
  /**
   * These effective v1 text choices are independent of native character substitution.
   */
  export interface EditorialTextDefaults {
    normalizeOfficeTypographyAst: boolean
    preserveLogicalBreaks: boolean
    thinSpaces: boolean
    typography: boolean
  }
  export interface EffectiveOptions {
    entrypoint: string
    values: {
      [k: string]: unknown
    }
  }
  export interface EmbeddedMedia {
    asset: SafeInteger | null
    base64: string
    contentType: string
    fileref: string
    source: SourceRef
  }
  export type EngineError = Diagnostic | RequiredResources
  export interface ExcludedNumbering {
    container: ListContainer
    family: string | null
    level: number | null
    resolvedParagraph: SafeInteger
  }
  export interface ExpandedName {
    local: string
    namespace: string | null
    prefix: string | null
  }
  export interface FileRefFragment {
    endByte: SafeInteger
    source: SafeInteger
    /**
     * Half-open UTF-8 byte range within the selected tagged text leaf, whose
     * run carries its decoded range in the physical XML text when applicable.
     */
    startByte: SafeInteger
    taggedText: SafeInteger
  }
  export interface FixedLayout {
    height: number | null
    id: string
    left: number | null
    page: SafeInteger | null
    rotationDegrees: number | null
    top: number | null
    width: number | null
    zIndex: SafeInteger | null
  }
  export type GeneratedNumberPolicy = ('preserve' | 'omit') | 'materialize'
  export interface Handle {
    session: SafeInteger
    slot: SafeInteger
  }
  export interface HubDocument {
    diagnostics: Diagnostic[]
    draft: HubDraft
    sourceHash: string
    /**
     * Fully serialized and bounded before this stage is adopted.
     */
    xml: number[]
  }
  export interface HubDraft {
    catalog: HubRule[]
    effectiveOptions: EffectiveOptions
    equations: HubEquation[]
    inventory: PropertyInventory
    language: string | null
    /**
     * Tagged nodes omitted by the MathTools preparation step.
     */
    mathOmissions: SafeInteger[]
    media: HubMedia
    nodes: HubPropertyNode[]
    references: HubReferences
    tables: CalsTable[]
    tagged: TaggedId
    versions: Versions
  }
  export interface HubEquation {
    field: HubMathField | null
    mediaPlacement: SafeInteger | null
    result: MathMlResult
    sourceKind: MathSourceKind
    sourceNode: SafeInteger
    taggedNode: SafeInteger
  }
  export type HubId = Handle & { readonly [handleKind]: "HubId" }
  export interface HubIndexCrossReference {
    linkend: string | null
    sourceNode: SafeInteger
    targetTopic: SafeInteger | null
    text: string
    usage: ReferenceUse
  }
  export interface HubIndexTerm {
    crossReferences: HubIndexCrossReference[]
    id: string
    levels: SafeInteger[]
    pageNumber: string | null
    pageNumberRole: string | null
    pageNumberSource: SafeInteger | null
    placement: SafeInteger | null
    sourceNode: SafeInteger
    sourcePage: SafeInteger | null
  }
  export interface HubMathField {
    /**
     * Insert before this immediate tagged child, or append to the tagged parent.
     */
    attachment: TaggedAttachment
    source: SourceRef
    /**
     * Physical source occurrence. For an attribute this identifies its owning element.
     */
    sourceNode: SafeInteger
  }
  export interface HubMedia {
    /**
     * Copied bytes retain their source encoding. A byte copy does not imply a codec.
     */
    assets: Artifact[]
    embedded: EmbeddedMedia[]
    placements: MediaPlacement[]
    tableAlternatives: TableMediaAlternative[]
  }
  export interface HubProperties {
    attributes: {
      [k: string]: string
    }
    linkedStyles: string[]
    outcomes: PropertyOutcome[]
    tabs: {
      [k: string]: string
    }[]
    wrappers: string[]
  }
  export interface HubPropertyNode {
    properties: HubProperties
    taggedNode: SafeInteger
  }
  export interface HubReference {
    attachment: TaggedAttachment | null
    /**
     * Runs covered by this particular link occurrence, including ranges split across paragraphs.
     */
    contentRuns: TaggedRunRef[]
    href: string | null
    id: string | null
    linkend: string | null
    name: string
    number: number | null
    placement: SafeInteger
    remap: string | null
    role: string | null
    sourceNode: SafeInteger
    /**
     * Physical use, which can wrap an object at a different source node.
     */
    useSource: SafeInteger
  }
  export interface HubReferences {
    elements: HubReference[]
    indexTerms: HubIndexTerm[]
    /**
     * Tagged superscript wrappers remapped to phrase because their only meaningful children are footnotes.
     */
    noteOnlySuperscripts: SafeInteger[]
  }
  export interface HubRule {
    groupPath?: string[]
    key: StyleKey | null
    layoutType: string
    name: string
    nativeName: string
    properties: HubProperties
    sourceNode: SafeInteger | null
  }
  export type IdmlSpacePolicy = 'indesign-thin-to-nnbsp-v1' | 'preserve'
  /**
   * Color management performed by the pinned image Worker.
   */
  export type ImageColorTransform = 'cmyk-to-srgb-v1'
  export type ImageConversionPolicy = 'tiff-to-png-v1' | 'psd-to-png-v1' | 'tiff-and-psd-to-png-v1'
  export type ImageConversionRecipe = 'tiff-to-png-v1' | 'psd-to-png-v1'
  export interface ImageConversionRequest {
    colorTransform?: ImageColorTransform | null
    height: SafeInteger
    iccByteLength?: SafeInteger | null
    iccSha256?: string | null
    index: SafeInteger
    orientation: SafeInteger
    origin: MediaOrigin
    psdComposite?: PsdComposite | null
    recipe: ImageConversionRecipe
    source: SourceRef
    sourceByteLength: SafeInteger
    /**
     * Canonical base64 for package or embedded originals. Manifest bytes stay with the host.
     */
    sourceData?: string | null
    sourceMediaType: string
    sourceSha256: string
    width: SafeInteger
  }
  export interface ImageDerivativeReceipt {
    assetSha256: string
    colorTransform?: ImageColorTransform | null
    converter: string
    converterVersion: string
    height: SafeInteger
    index: SafeInteger
    outputByteLength: SafeInteger
    outputMediaType: string
    outputSha256: string
    recipe: ImageConversionRecipe
    sourceByteLength: SafeInteger
    sourceMediaType: string
    sourceSha256: string
    width: SafeInteger
  }
  export interface IndexPageMarker {
    end: boolean
    hiddenText: string | null
    number: string
    /**
     * HiddenText or URL destination (or its referring Hyperlink).
     */
    owner: SafeInteger
    source: SafeInteger
  }
  export interface IndexTopic {
    name: string
    node: SafeInteger
    parent: SafeInteger | null
    sortAs: string | null
  }
  export interface InspectOptions {
    compatibility: CompatibilityOptions
  }
  export interface Inspection {
    effectiveOptions: EffectiveOptions
    links: SourceLink[]
    options: InspectOptions
    sourceHash: string
    sourceIds: SourceRef[]
    styleUsages: StyleUsage[]
    styles: StyleDescription[]
  }
  export interface Limits {
    maxArtifactBytes: PositiveLimit
    maxEntries: PositiveLimit
    maxExpandedBytes: PositiveLimit
    maxMediaCacheBytes: PositiveLimit
    maxPackageBytes: PositiveLimit
    maxPartBytes: PositiveLimit
    maxXmlDepth: PositiveLimit
    maxXmlNodes: PositiveLimit
    maxXmlTextBytes: PositiveLimit
  }
  export interface ListAnalysis {
    lists: SemanticList[]
    mapped: MappedId
    markers: ListMarker[]
    method: string
    neutralizedBullets: SafeInteger
    omittedNumbers: SafeInteger
  }
  /**
   * Paragraph references index MappedDocument.paragraphs, lists index ListAnalysis.lists.
   */
  export type ListBlock =
    | {
        paragraph: SafeInteger
      }
    | {
        list: SafeInteger
      }
  export interface ListContainer {
    captionNode: SafeInteger | null
    placement: SafeInteger
  }
  export interface ListMarker {
    /**
     * Other native constituents of the same resolved marker, including conflicting instructions.
     */
    additionalConstituents?: NumberingConstituent[]
    container: ListContainer
    counter: SafeInteger | null
    disposition: MarkerDisposition
    editorialParagraph: SafeInteger
    numberingScope: NumberingScope
    paragraph: SafeInteger
    placement: SafeInteger
    properties: {
      [k: string]: string
    }
    source: SourceRef
  }
  export interface Locator {
    column: SafeInteger
    line: SafeInteger
    unit: OffsetUnit
  }
  export interface MappedDocument {
    editorial: EditorialId
    events: EditorialEvent[]
    mappingDeletedTargets?: SafeInteger[]
    /**
     * Explicit character rule for each retained native mathematical field occurrence.
     */
    mathFieldRules?: {
      /**
       * This interface was referenced by `undefined`'s JSON-Schema definition
       * via the `patternProperty` "^\d+$".
       */
      [k: string]: SafeInteger
    }
    paragraphs: MappedParagraph[]
    profile: MappingProfile
    referencePolicy?: ReferencePolicy | null
    selectedPlacements: SafeInteger[]
  }
  export type MappedId = Handle & { readonly [handleKind]: "MappedId" }
  export interface MappedParagraph {
    mathFields: SafeInteger[]
    paragraph: SafeInteger
    /**
     * Index in MappingProfile.rules. Absent for preassociated system defaults.
     */
    rule: SafeInteger | null
    runs: MappedRun[]
  }
  export interface MappedRun {
    rules: SafeInteger[]
    run: SafeInteger
    text: string
  }
  export interface MappingProfile {
    idmlSpacePolicy: IdmlSpacePolicy & string
    name: string
    profileVersion: number
    roles: string[]
    rules: MappingRule[]
    softHyphenPolicy: SoftHyphenPolicy & string
  }
  export interface MappingRule {
    /**
     * Reusable policy for this named paragraph style. Actual losses belong to the receipt.
     */
    generatedNumberPolicy: GeneratedNumberPolicy & string
    roles: string[]
    source: QualifiedStyle
    target: MappingTarget
  }
  export type MappingTarget =
    | {
        kind: 'Neutral'
      }
    | {
        kind: 'Delete'
      }
    | {
        kind: 'Plain'
      }
    | {
        kind: 'Para'
      }
    | {
        kind: 'Header'
        level: number
      }
    | {
        kind: 'BlockQuote'
      }
    | {
        kind: 'NativeList'
      }
    | {
        kind: 'OrderedList'
      }
    | {
        kind: 'BulletList'
      }
    | {
        definitionRole: string
        kind: 'DefinitionList'
        termRole: string
      }
    | {
        kind: 'LineBlock'
      }
    | {
        kind: 'CodeBlock'
      }
    | {
        kind: 'HorizontalRule'
      }
    | {
        kind: 'Div'
      }
    | {
        kind: 'Table'
      }
    | {
        kind: 'Figure'
      }
    | {
        adapterVersion: string
        format: string
        kind: 'RawBlock'
      }
    | {
        kind: 'Str'
      }
    | {
        kind: 'Space'
      }
    | {
        kind: 'SoftBreak'
      }
    | {
        kind: 'LineBreak'
      }
    | {
        kind: 'Emph'
      }
    | {
        kind: 'Strong'
      }
    | {
        kind: 'Underline'
      }
    | {
        kind: 'Strikeout'
      }
    | {
        kind: 'Superscript'
      }
    | {
        kind: 'Subscript'
      }
    | {
        kind: 'SmallCaps'
      }
    | {
        kind: 'Quoted'
        quoteType: QuoteType
      }
    | {
        kind: 'Code'
      }
    | {
        kind: 'Math'
      }
    | {
        kind: 'Link'
      }
    | {
        kind: 'Image'
      }
    | {
        kind: 'Note'
      }
    | {
        citationAttribute: string
        kind: 'Cite'
      }
    | {
        kind: 'Span'
      }
    | {
        adapterVersion: string
        format: string
        kind: 'RawInline'
      }
  export type MarkerDisposition =
    | {
        kind: 'native'
      }
    | {
        kind: 'materialized'
        label: string
        rule: SafeInteger | null
      }
    | {
        kind: 'neutralizedBullet'
      }
    | {
        diagnostic: Diagnostic | null
        fallbackToParagraph: boolean
        kind: 'omitted'
        scope: OmissionScope
      }
    | {
        diagnostic: Diagnostic
        kind: 'unresolved'
      }
  export type MathConversionStatus = 'qualified' | 'failed' | 'textFallback'
  export type MathDisplay = 'inline' | 'block'
  export interface MathMlResult {
    display: MathDisplay
    mathml: string
    snapshots: MathSnapshot[]
    source: SourceRef
  }
  export interface MathOccurrence {
    boundary: SafeInteger
    index: SafeInteger
    mathmlHash: string
    mode: MathDisplay
    owner: SafeInteger
    placement: SafeInteger
    resolvedField: SafeInteger | null
    source: SourceRef
  }
  export interface MathRequest {
    diagnostics: Diagnostic[]
    mathml: string
    occurrence: MathOccurrence
    sourceKind: MathSourceKind
  }
  export interface MathSnapshot {
    stage: MathStage
    xml: string
  }
  export type MathSourceKind = 'embeddedWmf' | 'mathToolsAttribute' | 'mathToolsProperty' | 'mathToolsElement'
  export type MathStage =
    | 'mtef-xml'
    | 'color-range'
    | 'xml2mml'
    | 'map-fonts'
    | 'handle-whitespace'
    | 'operator-elements'
    | 'combine-elements'
    | 'split-elements'
    | 'repair-subsup'
    | 'clean-up'
  export interface MathSupplement {
    converter: string
    converterVersion: string
    diagnostics: Diagnostic[]
    generation: SafeInteger
    modelHash: string
    occurrence: MathOccurrence
    preparation: PreparationId
    profileHash: string
    status: MathConversionStatus
    tex: string
  }
  export interface MediaDimensions {
    actualPpi: string | null
    effectivePpi: string | null
    fixedLayout: boolean
    /**
     * @minItems 2
     * @maxItems 2
     */
    imagePixels: [number, number] | null
    /**
     * @minItems 2
     * @maxItems 2
     */
    shapePoints: [number, number] | null
  }
  export type MediaMatch = 'path' | 'relativeToPart' | 'uniqueBasename'
  export type MediaOrigin =
    | {
        id: string
        kind: 'manifest'
      }
    | {
        id: string
        kind: 'package'
      }
    | {
        id: SafeInteger
        kind: 'embedded'
      }
  export type MediaPlaceholder =
    'missing' | 'ambiguous' | 'nonEmbeddable' | 'invalidData' | 'budget' | 'extractionDisabled'
  /**
   * A compatibility reference can change without changing the original file bytes.
   */
  export interface MediaPlacement {
    alt: string | null
    artifact: boolean
    caption: string | null
    dimensions: MediaDimensions
    embedded: boolean
    fileref: string
    graphicKind: string
    graphicNode: SafeInteger
    originalReference: string | null
    resource: MediaResource
    source: SourceRef
    sourceNode: SafeInteger
    taggedNode: SafeInteger
    variants: MediaVariant[]
  }
  export interface MediaResource {
    asset: SafeInteger | null
    matchedBy: MediaMatch | null
    origin: MediaOrigin | null
    placeholder: MediaPlaceholder | null
  }
  export interface MediaVariant {
    condition: string
    fileref: string
  }
  export interface NamespaceDeclaration {
    prefix: string
    uri: string
  }
  export interface NativeNote {
    author: string | null
    blocks: NoteBlock[]
    created: string | null
    kind: NoteKind
    modified: string | null
    node: SafeInteger
  }
  export interface NestedApplication {
    dropCapLines: SafeInteger | null
    instructionNode: SafeInteger
    style: StyleKey
  }
  export interface NoteBlock {
    /**
     * Physical text / inline object sources. Text ranges count decoded Unicode scalars.
     */
    content: NoteContent[]
  }
  export interface NoteContent {
    node: SafeInteger
    range: DecodedRange | null
  }
  export type NoteKind = 'footnote' | 'endnote' | 'revision' | 'pagination'
  export type NumberDelimiter = 'Period' | 'OneParen' | 'TwoParens'
  export type NumberStyle = 'Decimal' | 'UpperAlpha' | 'LowerAlpha' | 'UpperRoman' | 'LowerRoman'
  export interface NumberingConstituent {
    editorialParagraph: SafeInteger
    placement: SafeInteger
    properties: {
      [k: string]: string
    }
    source: SourceRef
  }
  export interface NumberingScope {
    acrossDocuments: boolean | null
    acrossStories: boolean | null
  }
  export type OffsetUnit = 'unicodeScalar'
  export type OmissionScope = 'occurrence' | 'reusableRule'
  /**
   * An index into this generation’s editorial paragraphs. Any retained numbered constituent
   * identifies its one logical generated number.
   */
  export interface OmitGeneratedNumber {
    editorial: EditorialId
    paragraph: SafeInteger
  }
  export interface OperationOutput {
    diagnostics: Diagnostic[]
    value: unknown
    versions: Versions
  }
  export interface OrderedListAttributes {
    delimiter: NumberDelimiter
    start: SafeInteger
    style: NumberStyle
  }
  export interface PackageMetadata {
    documentPath?: string | null
    entryOrder: string[]
    expandedBytes: SafeInteger
    limits: Limits
    manifest: ResourceEntry[]
    packageBytes: SafeInteger
    parts: {
      [k: string]: PartMetadata
    }
    sourceHash: string
  }
  export interface PandocProjection {
    ast: unknown
    capabilities: ProjectionCapability[]
    receipt: ProjectionReceipt
    resources: ProjectionResource[]
  }
  export interface ParagraphBreak {
    placement: SafeInteger
    /**
     * For U+2029 in decoded Content. A native Br has no text offset.
     */
    range: DecodedRange | null
  }
  /**
   * Membership in one break-bounded paragraph, in placement order.
   */
  export interface ParagraphConstituent {
    placement: SafeInteger
    sourceNode: SafeInteger
    style: StyleKey | null
  }
  export interface ParagraphMathToolsRange {
    characterPlacement: SafeInteger | null
    /**
     * Index into ResolvedSource.math_tools_fields.
     */
    field: SafeInteger
    paragraphPlacement: SafeInteger
  }
  export interface PartMetadata {
    byteLength: SafeInteger
    compressedBytes: SafeInteger
    crc32: number
    directory: boolean
  }
  export interface PartReference {
    source: SourceRef
    src: string
  }
  export type PhaseData =
    | {
        beforeWorkspaceFilter: WorkspaceBoundary
        content: ContentField[]
        document: CompoundDocument
        parts: {
          [k: string]: XmlArena
        }
        phase: 'compound'
        references: PartReference[]
      }
    | {
        document: ResolvedSource
        phase: 'sorted'
      }
    | {
        document: TaggedDocument
        phase: 'tagged'
      }
    | {
        phase: 'hub'
        xml: string
      }
    | {
        document: EditorialDocument
        phase: 'editorial'
      }
  export interface PhaseDocument {
    data: PhaseData
    generation: SafeInteger
    schemaVersion: number
    stage: StageRef
  }
  export type PositiveLimit = number
  export type PreparationId = Handle & { readonly [handleKind]: "PreparationId" }
  export interface ProjectionCapability {
    ast: ProjectionRepresentation
    construction: string
    model: ProjectionRepresentation
    occurrences: SafeInteger
    outputs: {
      [k: string]: ProjectionOutputCapability
    }
  }
  export type ProjectionFormat = 'ast' | 'markdown' | 'docx' | 'odt' | 'epub'
  /**
   * A retained native index marker has no Pandoc node; its source-to-topic edge remains addressable.
   */
  export interface ProjectionIndexPlacement {
    placement: SafeInteger
    relationship: ReferenceUse
    source: SourceRef
    sourceIdentity: string
    sourceNode: SafeInteger
    topic: SourceRef
    topicIdentity: string
    topicName: string
    topicNode: SafeInteger
  }
  /**
   * Explicit metadata values. Rich values refer to retained editorial paragraphs of this generation.
   */
  export type ProjectionMetadata =
    | {
        kind: 'MetaMap'
        value: {
          [k: string]: ProjectionMetadata
        }
      }
    | {
        kind: 'MetaList'
        value: ProjectionMetadata[]
      }
    | {
        kind: 'MetaBool'
        value: boolean
      }
    | {
        kind: 'MetaString'
        value: string
      }
    | {
        kind: 'MetaInlines'
        value: ProjectionParagraph
      }
    | {
        kind: 'MetaBlocks'
        value: ProjectionParagraph[]
      }
  export interface ProjectionOutputCapability {
    /**
     * AST-side contract provided to the specified target. Writer evidence is a separate qualification.
     */
    representation: ProjectionRepresentation
    requirement: string
    writerQualified: boolean
  }
  export interface ProjectionParagraph {
    editorial: EditorialId
    paragraph: SafeInteger
  }
  export interface ProjectionParagraphOrigin {
    constituents: SafeInteger[]
    mathFields: SafeInteger[]
    note: NoteKind | null
    paragraph: SafeInteger
    placement: SafeInteger
    runs: ProjectionRunOrigin[]
    source: SourceRef
    sourceBreak: ParagraphBreak | null
  }
  export interface ProjectionPreparation {
    generation: SafeInteger
    id: PreparationId
    imageRequests?: ImageConversionRequest[]
    mathRequests: MathRequest[]
    modelHash: string
    profileHash: string
    resources: ProjectionResource[]
    target: ProjectionTarget
  }
  export interface ProjectionReceipt {
    events: EditorialEvent[]
    indexPlacements: ProjectionIndexPlacement[]
    listAnalysis: ListAnalysis
    math: MathSupplement[]
    mathFieldRules?: {
      /**
       * This interface was referenced by `undefined`'s JSON-Schema definition
       * via the `patternProperty` "^\d+$".
       */
      [k: string]: SafeInteger
    }
    modelHash: string
    paragraphs: ProjectionParagraphOrigin[]
    preparation: PreparationId
    profileHash: string
    sourceHash: string
    target: ProjectionTarget
  }
  export type ProjectionRepresentation = 'native' | 'qualifiedTransformation' | 'metadataRetained' | 'notProjected'
  export interface ProjectionResource {
    alternative: string | null
    /**
     * Embedded or package bytes owned by the IDML source. External files stay with the manifest host.
     */
    bytes: number[] | null
    captionNode: SafeInteger | null
    derivation?: ImageDerivativeReceipt | null
    graphicNode: SafeInteger
    matchedBy: MediaMatch | null
    mediaType: string | null
    origin: MediaOrigin | null
    originalReference: string | null
    /**
     * Exact local path used in Image. Only qualified content obtains an AST path.
     */
    path: string | null
    placeholder: MediaPlaceholder | null
    placement: SafeInteger
    sha256: string | null
    shapeNode: SafeInteger
    source: SourceRef
  }
  export interface ProjectionRunOrigin {
    kind: RunKind
    mappingRules: SafeInteger[]
    placement: SafeInteger
    range: DecodedRange | null
    source: SourceRef
  }
  export interface ProjectionTarget {
    definitions: DefinitionRelation[]
    format: ProjectionFormat & string
    imageConversion?: ImageConversionPolicy | null
    metadata: {
      [k: string]: ProjectionMetadata
    }
    omitNumbers: OmitGeneratedNumber[]
    profileVersion: number
    rawContracts: RawContract[]
    /**
     * Shared manifests require placement evidence for the full member path.
     */
    requireQualifiedMediaPath?: boolean
    standalone: boolean
    unavailableResources: {
      [k: string]: MediaPlaceholder
    }
  }
  export interface PropertyInventory {
    declaredUnsupported: number
    ignored: number
    mapped: number
    valueRules: number
  }
  export type PropertyOutcome =
    | PropertyTrace
    | {
        kind: 'unlisted'
        name: string
        sourceNode: SafeInteger | null
      }
  export interface PropertyTrace {
    line: number
    matchedLines: number[]
    ruleId: string
    /**
     * Compound index of the physical property or its owning attribute element.
     */
    sourceNode: SafeInteger | null
  }
  /**
   * Offsets into the hash-bound PSD and the transparency semantics of its saved composite.
   */
  export interface PsdComposite {
    alpha: boolean
    compositeOffset: SafeInteger
    layerCount: SafeInteger
    layerSectionOffset: SafeInteger
    /**
     * RGB is implicit in descriptors produced by SDK 0.6.0.
     */
    mode?: PsdCompositeMode | null
    /**
     * Photoshop's saved Gray composite is blended against white at partial alpha.
     */
    whiteMatte?: boolean | null
  }
  /**
   * Color interpretation of the admitted, saved PSD composite.
   */
  export type PsdCompositeMode = 'bitmap' | 'grayscale' | 'rgb' | 'cmyk'
  export interface QualifiedStyle {
    category: StyleCategory
    groupPath: string[]
    name: string
  }
  export type QuoteType = 'SingleQuote' | 'DoubleQuote'
  export interface RawContract {
    adapterVersion: string
    format: string
  }
  export interface ReferenceEdge {
    /**
     * Defining Hyperlink, owning EndnoteRange or Topic, as applicable.
     */
    owner: SafeInteger | null
    perStoryNumber: number | null
    source: SafeInteger
    target: ReferenceTarget
    usage: ReferenceUse
  }
  /**
   * Source-node keys address the immutable compound. An identity addresses a particular
   * occurrence of a physical XML node and survives session and stage-handle changes.
   */
  export interface ReferenceGraph {
    edges: ReferenceEdge[]
    indexLabels: {
      /**
       * This interface was referenced by `undefined`'s JSON-Schema definition
       * via the `patternProperty` "^\d+$".
       */
      [k: string]: string
    }
    nodes: {
      /**
       * This interface was referenced by `undefined`'s JSON-Schema definition
       * via the `patternProperty` "^\d+$".
       */
      [k: string]: ReferenceNode
    }
    notes: NativeNote[]
    pageMarkers: IndexPageMarker[]
    restartEndnotes: boolean
    topics: IndexTopic[]
  }
  export interface ReferenceNode {
    identity: string
    kind: string
    source: SourceRef
  }
  export type ReferencePolicy = 'keep-text' | 'strict'
  export type ReferenceTarget =
    | {
        kind: 'internal'
        node: SafeInteger
      }
    | {
        destination: SafeInteger | null
        href: string
        kind: 'external'
      }
    | {
        kind: 'unresolved'
        reason: string
      }
  export type ReferenceUse =
    | 'hyperlink'
    | 'pageItem'
    | 'pageDestination'
    | 'footnoteCall'
    | 'endnoteCall'
    | 'endnoteBacklink'
    | 'indexPlacement'
    | 'indexSourcePage'
    | 'see'
    | 'seeAlso'
  export type RelationKind =
    | 'storyId'
    | 'storyRef'
    | 'figureRef'
    | 'footnote'
    | 'endnote'
    | 'endnoteRange'
    | 'paginationNote'
    | 'paginationCondition'
    | 'revisionNote'
    | 'pageReference'
    | 'xmlContent'
  export interface RequiredResources {
    code: ResourceCode
    needs: ResourceNeed[]
  }
  export interface ResolutionEffects {
    discardTagging: boolean
    fixedLayout: boolean
    includeOffWorkspace: boolean
    workspaceTolerancePt: number
  }
  export interface ResolvedFrame {
    layer: SafeInteger | null
    next: SafeInteger | null
    node: SafeInteger
    previous: SafeInteger | null
    story: SafeInteger | null
  }
  export interface ResolvedMathToolsField {
    fieldPlacement: SafeInteger
    /**
     * Paragraph traversal slot. An attribute opens its owner's content after Properties,
     * a direct field uses its physical position, and a property closes its owner's content.
     * A closing slot can equal ordered_nodes.len().
     */
    insertionBoundary: SafeInteger
    kind: MathSourceKind
    ownerPlacement: SafeInteger
  }
  export interface ResolvedNode {
    node: SafeInteger
    parent: SafeInteger | null
  }
  /**
   * Placements index ordered_nodes. Source indexes refer to the immutable compound.
   */
  export interface ResolvedParagraph {
    constituents: ParagraphConstituent[]
    distinctStyles: SafeInteger
    endBreak: ParagraphBreak | null
    /**
     * Break-bounded field membership and its enclosing style ranges, independent of text runs.
     */
    mathToolsRanges?: ParagraphMathToolsRange[]
    paragraphRange: SafeInteger
    placement: SafeInteger
    runs: ResolvedRun[]
    scope: SafeInteger
    style: StyleKey | null
    /**
     * First constituent with the group's single named paragraph style, in the placement arena.
     */
    stylePlacement: SafeInteger | null
  }
  export interface ResolvedRun {
    characterRange: SafeInteger | null
    characterStyle: StyleKey | null
    kind: RunKind
    nested: NestedApplication | null
    /**
     * Occurrence of the native paragraph range in the ordered placement arena.
     */
    paragraphPlacement: SafeInteger
    paragraphRange: SafeInteger
    placement: SafeInteger
    range: DecodedRange | null
    sourceNode: SafeInteger
    text: string
  }
  /**
   * Source node indexes address the immutable parent compound. Ordered-node parents
   * address the placement list instead, so that moved anchors retain their original identity.
   */
  export interface ResolvedSource {
    backingStories: SafeInteger[]
    effectiveOptions: EffectiveOptions
    effects: ResolutionEffects
    frames: ResolvedFrame[]
    hasNestedInstructions: boolean
    /**
     * All placed fields in post-Document order, independent of Hub conversion options.
     */
    mathToolsFields?: ResolvedMathToolsField[]
    options: CompatibilityOptions
    orderedNodes: ResolvedNode[]
    paragraphs: ResolvedParagraph[]
    referenceGraph: ReferenceGraph
    relations: SourceRelation[]
    sourceHash: string
    storyOrder: string[]
    tables: TableModel[]
    workspace: WorkspaceBoundary
    xmlTags: SourceXmlTag[]
  }
  export type ResourceCode = 'resource_required'
  export interface ResourceEntry {
    byteLength: SafeInteger
    relativePath: string
    resourceId: string
    sha256: string | null
  }
  export interface ResourceNeed {
    maxBytes: SafeInteger
    purpose: ResourcePurpose
    resourceId: string
  }
  export type ResourcePurpose = 'image' | 'transform'
  export type RunKind =
    | 'text'
    | 'variableResult'
    | 'tab'
    | 'endNestedStyle'
    | 'footnoteMarker'
    | 'indentToHere'
    | 'rightTab'
    | 'pageNumber'
    | 'processingInstruction'
    | 'object'
  export type SafeInteger = number
  export interface SemanticList {
    attributes: OrderedListAttributes | null
    container: ListContainer
    family: string | null
    items: ListBlock[][]
    level: number
    parent: SafeInteger | null
  }
  export type Severity = 'info' | 'warning' | 'error'
  export type SoftHyphenPolicy = 'preserve' | 'remove'
  export type SortedId = Handle & { readonly [handleKind]: "SortedId" }
  export interface SourceLink {
    property: string
    reference: string
    source: SourceRef
  }
  export interface SourceRef {
    locator: Locator
    nativeId: string | null
    part: string
  }
  export interface SourceRelation {
    kind: RelationKind
    number: number | null
    source: SafeInteger
    target: SafeInteger | null
    value: string | null
  }
  /**
   * Native tag and XMLAttribute compound indexes, including unplaced and backing-story tags.
   */
  export interface SourceXmlTag {
    attributes: SafeInteger[]
    backing: boolean
    soleCellChild: boolean
    sourceNode: SafeInteger
  }
  export type StageRef =
    | {
        id: DocumentId
        kind: 'document'
      }
    | {
        id: CompoundId
        kind: 'compound'
      }
    | {
        id: SortedId
        kind: 'sorted'
      }
    | {
        id: TaggedId
        kind: 'tagged'
      }
    | {
        id: HubId
        kind: 'hub'
      }
    | {
        id: EditorialId
        kind: 'editorial'
      }
    | {
        id: MappedId
        kind: 'mapped'
      }
    | {
        id: PreparationId
        kind: 'preparation'
      }
  export type StyleCategory = 'paragraph' | 'character' | 'object' | 'table' | 'cell'
  export interface StyleDescription {
    basedOn: BasedOn | null
    effectiveProperties: StyleProperty[]
    groupPath: string[]
    /**
     * Candidate Hub name. Colliding candidates stay visible in the catalog.
     */
    hubSlug: string
    key: StyleKey
    name: string
    nativeProperties: StyleProperty[]
    normalizedGroupPath: string[]
    normalizedName: string
    source: SourceRef
  }
  export interface StyleKey {
    category: StyleCategory
    nativeId: string
  }
  export interface StyleProperty {
    name: ExpandedName
    representation: StylePropertyRepresentation
    source: SourceRef
    value: string
  }
  export type StylePropertyRepresentation = 'attribute' | 'element'
  export interface StyleUsage {
    category: StyleCategory
    property: string
    reference: string
    source: SourceRef
    style: StyleKey | null
  }
  export interface TableCell {
    column: SafeInteger | null
    /**
     * Ordered roots of the original content subtrees, including nested tables.
     */
    content: SafeInteger[]
    /**
     * Physical reference nodes in this cell, addressable in the native reference graph.
     */
    references: SafeInteger[]
    row: SafeInteger | null
    source: SafeInteger
    /**
     * RowSpan then ColumnSpan. Missing attributes stay observable on the immutable source.
     *
     * @minItems 2
     * @maxItems 2
     */
    span: [SafeInteger, SafeInteger]
    style: string | null
  }
  export interface TableColumn {
    source: SafeInteger
    width: string | null
  }
  export interface TableMediaAlternative {
    alternative: SafeInteger
    resource: MediaResource
    taggedTable: SafeInteger
  }
  export interface TableModel {
    bodyRows: SafeInteger | null
    caption: SafeInteger | null
    cells: TableCell[]
    columnCount: SafeInteger | null
    columns: TableColumn[]
    epubAlternative: TableVariant | null
    footerRows: SafeInteger | null
    headerRows: SafeInteger | null
    primary: TableVariant
    /**
     * Physical Row nodes in source order. Cell coordinates use the source Name.
     */
    rows: TableRow[]
    style: string | null
  }
  export interface TableRow {
    /**
     * Indices in TableModel::cells in document order.
     */
    cells: SafeInteger[]
    number: SafeInteger | null
    section: TableSection | null
    source: SafeInteger | null
  }
  export type TableSection = 'head' | 'body' | 'foot'
  export interface TableVariant {
    /**
     * Ordered contributing physical nodes, including malformed or suppressed alternatives.
     */
    parts: SafeInteger[]
    source: SafeInteger
  }
  export type TagOrigin = 'generated' | 'embedded' | 'native' | 'run'
  /**
   * A reference is inserted immediately before this tagged child; None denotes
   * the end of the receiver. Both coordinates index TaggedDocument.nodes.
   */
  export interface TaggedAttachment {
    before: SafeInteger | null
    parent: SafeInteger
  }
  export interface TaggedDocument {
    discardTagging: boolean
    effectiveOptions: EffectiveOptions
    fixedLayout: boolean
    /**
     * Actual insertions after tagged cleanup, including repeated placements.
     */
    mathToolsFields?: TaggedMathToolsField[]
    nodes: TaggedNode[]
    options: CompatibilityOptions
    sorted: SortedId
    srcpaths: boolean
  }
  export type TaggedId = Handle & { readonly [handleKind]: "TaggedId" }
  export interface TaggedMathToolsField {
    attachment: TaggedAttachment
    field: SafeInteger
  }
  export interface TaggedNode {
    /**
     * Keys use Clark notation for namespaced attributes and local names otherwise.
     */
    attributes: {
      [k: string]: string
    }
    name: ExpandedName | null
    namespaces: {
      [k: string]: string
    }
    /**
     * Decoded scalar range when unstyled native note text has no paragraph run.
     */
    noteTextRange?: DecodedRange | null
    origin: TagOrigin
    parent: SafeInteger | null
    placement: SafeInteger | null
    /**
     * Indexes into the parent resolved source; multiple fragments can share one original range.
     */
    run: TaggedRunRef | null
    sourceNode: SafeInteger | null
    sourcePath: string | null
  }
  export interface TaggedRunRef {
    paragraph: SafeInteger
    run: SafeInteger
  }
  export interface Versions {
    engineVersion: string
    profileVersion: 1
    protocolVersion: 1
    schemaVersion: 1
  }
  export interface WorkspaceBoundary {
    compound: CompoundId
    generation: SafeInteger
    objects: WorkspaceObject[]
  }
  export interface WorkspaceDecision {
    onWorkspace: boolean
    source: SourceRef
  }
  export interface WorkspaceObject {
    decision: boolean | null
    kind: string
    layout: FixedLayout | null
    nativeOnWorkspace: boolean
    node: SafeInteger
    onWorkspace: boolean
    reason: WorkspaceReason
    source: SourceRef
  }
  export interface WorkspacePolicy {
    compound: CompoundId
    decisions: WorkspaceDecision[]
    generation: SafeInteger
  }
  export type WorkspaceReason =
    'inside' | 'outside' | 'noSpread' | 'incompletePath' | 'nonstandardSpread' | 'unsupportedShape' | 'groupChildren'
  export interface XmlArena {
    nodes: XmlNode[]
  }
  export interface XmlAttribute {
    name: ExpandedName
    value: string
  }
  export type XmlNode = {
    locator: Locator
    namespaceDeclarations?: NamespaceDeclaration[]
    parent: SafeInteger | null
  } & (
    | {
        attributes: XmlAttribute[]
        kind: 'element'
        name: ExpandedName
      }
    | {
        kind: 'text'
        value: string
      }
    | {
        kind: 'cdata'
        value: string
      }
    | {
        kind: 'comment'
        value: string
      }
    | {
        data: string | null
        kind: 'processingInstruction'
        target: string
      }
  )
}

export type Artifact = Output.Artifact
export type ArtifactSet = Output.ArtifactSet
export type BasedOn = Output.BasedOn
export type CalsColumn = Output.CalsColumn
export type CalsEntry = Output.CalsEntry
export type CalsFileReference = Output.CalsFileReference
export type CalsRow = Output.CalsRow
export type CalsSection = Output.CalsSection
export type CalsTable = Output.CalsTable
export type CompoundDocument = Output.CompoundDocument
export type CompoundNode = Output.CompoundNode
export type ContentField = Output.ContentField
export type DecodedRange = Output.DecodedRange
export type DocBookMediaReference = Output.DocBookMediaReference
export type EditorialDocument = Output.EditorialDocument
export type EditorialEvent = Output.EditorialEvent
export type EditorialMedia = Output.EditorialMedia
export type EditorialParagraph = Output.EditorialParagraph
export type EditorialRun = Output.EditorialRun
export type EditorialTextDefaults = Output.EditorialTextDefaults
export type EffectiveOptions = Output.EffectiveOptions
export type EmbeddedMedia = Output.EmbeddedMedia
export type EngineError = Output.EngineError
export type ExcludedNumbering = Output.ExcludedNumbering
export type ExpandedName = Output.ExpandedName
export type FileRefFragment = Output.FileRefFragment
export type FixedLayout = Output.FixedLayout
export type HubDocument = Output.HubDocument
export type HubDraft = Output.HubDraft
export type HubEquation = Output.HubEquation
export type HubIndexCrossReference = Output.HubIndexCrossReference
export type HubIndexTerm = Output.HubIndexTerm
export type HubMathField = Output.HubMathField
export type HubMedia = Output.HubMedia
export type HubProperties = Output.HubProperties
export type HubPropertyNode = Output.HubPropertyNode
export type HubReference = Output.HubReference
export type HubReferences = Output.HubReferences
export type HubRule = Output.HubRule
export type ImageColorTransform = Output.ImageColorTransform
export type ImageConversionRequest = Output.ImageConversionRequest
export type ImageDerivativeReceipt = Output.ImageDerivativeReceipt
export type IndexPageMarker = Output.IndexPageMarker
export type IndexTopic = Output.IndexTopic
export type Inspection = Output.Inspection
export type ListAnalysis = Output.ListAnalysis
export type ListBlock = Output.ListBlock
export type ListContainer = Output.ListContainer
export type ListMarker = Output.ListMarker
export type MappedDocument = Output.MappedDocument
export type MappedParagraph = Output.MappedParagraph
export type MappedRun = Output.MappedRun
export type MarkerDisposition = Output.MarkerDisposition
export type MathMlResult = Output.MathMlResult
export type MathRequest = Output.MathRequest
export type MathSnapshot = Output.MathSnapshot
export type MathSourceKind = Output.MathSourceKind
export type MediaDimensions = Output.MediaDimensions
export type MediaMatch = Output.MediaMatch
export type MediaOrigin = Output.MediaOrigin
export type MediaPlacement = Output.MediaPlacement
export type MediaResource = Output.MediaResource
export type MediaVariant = Output.MediaVariant
export type NamespaceDeclaration = Output.NamespaceDeclaration
export type NativeNote = Output.NativeNote
export type NestedApplication = Output.NestedApplication
export type NoteBlock = Output.NoteBlock
export type NoteContent = Output.NoteContent
export type NoteKind = Output.NoteKind
export type NumberDelimiter = Output.NumberDelimiter
export type NumberStyle = Output.NumberStyle
export type NumberingConstituent = Output.NumberingConstituent
export type NumberingScope = Output.NumberingScope
export type OmissionScope = Output.OmissionScope
export type OrderedListAttributes = Output.OrderedListAttributes
export type PackageMetadata = Output.PackageMetadata
export type PandocProjection = Output.PandocProjection
export type ParagraphBreak = Output.ParagraphBreak
export type ParagraphConstituent = Output.ParagraphConstituent
export type ParagraphMathToolsRange = Output.ParagraphMathToolsRange
export type PartMetadata = Output.PartMetadata
export type PartReference = Output.PartReference
export type PhaseData = Output.PhaseData
export type PhaseDocument = Output.PhaseDocument
export type ProjectionCapability = Output.ProjectionCapability
export type ProjectionIndexPlacement = Output.ProjectionIndexPlacement
export type ProjectionOutputCapability = Output.ProjectionOutputCapability
export type ProjectionParagraphOrigin = Output.ProjectionParagraphOrigin
export type ProjectionPreparation = Output.ProjectionPreparation
export type ProjectionReceipt = Output.ProjectionReceipt
export type ProjectionRepresentation = Output.ProjectionRepresentation
export type ProjectionResource = Output.ProjectionResource
export type ProjectionRunOrigin = Output.ProjectionRunOrigin
export type PropertyInventory = Output.PropertyInventory
export type PropertyOutcome = Output.PropertyOutcome
export type PropertyTrace = Output.PropertyTrace
export type PsdComposite = Output.PsdComposite
export type PsdCompositeMode = Output.PsdCompositeMode
export type ReferenceEdge = Output.ReferenceEdge
export type ReferenceGraph = Output.ReferenceGraph
export type ReferenceNode = Output.ReferenceNode
export type ReferenceTarget = Output.ReferenceTarget
export type ReferenceUse = Output.ReferenceUse
export type RelationKind = Output.RelationKind
export type RequiredResources = Output.RequiredResources
export type ResolutionEffects = Output.ResolutionEffects
export type ResolvedFrame = Output.ResolvedFrame
export type ResolvedMathToolsField = Output.ResolvedMathToolsField
export type ResolvedNode = Output.ResolvedNode
export type ResolvedParagraph = Output.ResolvedParagraph
export type ResolvedRun = Output.ResolvedRun
export type ResolvedSource = Output.ResolvedSource
export type ResourceCode = Output.ResourceCode
export type ResourceNeed = Output.ResourceNeed
export type ResourcePurpose = Output.ResourcePurpose
export type RunKind = Output.RunKind
export type SemanticList = Output.SemanticList
export type SourceLink = Output.SourceLink
export type SourceRelation = Output.SourceRelation
export type SourceXmlTag = Output.SourceXmlTag
export type StyleDescription = Output.StyleDescription
export type StyleProperty = Output.StyleProperty
export type StylePropertyRepresentation = Output.StylePropertyRepresentation
export type StyleUsage = Output.StyleUsage
export type TableCell = Output.TableCell
export type TableColumn = Output.TableColumn
export type TableMediaAlternative = Output.TableMediaAlternative
export type TableModel = Output.TableModel
export type TableRow = Output.TableRow
export type TableSection = Output.TableSection
export type TableVariant = Output.TableVariant
export type TagOrigin = Output.TagOrigin
export type TaggedAttachment = Output.TaggedAttachment
export type TaggedDocument = Output.TaggedDocument
export type TaggedMathToolsField = Output.TaggedMathToolsField
export type TaggedNode = Output.TaggedNode
export type TaggedRunRef = Output.TaggedRunRef
export type Versions = Output.Versions
export type WorkspaceBoundary = Output.WorkspaceBoundary
export type WorkspaceObject = Output.WorkspaceObject
export type WorkspaceReason = Output.WorkspaceReason
export type XmlArena = Output.XmlArena
export type XmlAttribute = Output.XmlAttribute
export type XmlNode = Output.XmlNode
export type OperationOutput<T> = Omit<Output.OperationOutput, 'value'> & { value: T }
export type EngineResult<T> = OperationOutput<T> | { error: Output.EngineError }

export interface WasmEngine {
  free(): void
  analyzeLists(id: MappedId, omit: Array<OmitGeneratedNumber>): EngineResult<Output.ListAnalysis>
  applyMapping(id: EditorialId, profile: MappingProfile): EngineResult<Output.MappedId>
  applyMappingWith(id: EditorialId, request: MappingRequest): EngineResult<Output.MappedId>
  applyPhasePatch(stage: StageRef, patch: PhasePatch): EngineResult<Output.StageRef>
  artifacts(stage: StageRef, request: ArtifactRequest): EngineResult<Output.ArtifactSet>
  beforeWorkspaceFilter(compound: CompoundId, options: CompatibilityOptions): EngineResult<Output.WorkspaceBoundary>
  buildCompound(document: DocumentId, options: CompatibilityOptions): EngineResult<Output.CompoundId>
  buildEditorial(document: DocumentId, profile: EditorialProfile): EngineResult<Output.EditorialId>
  buildSorted(compound: CompoundId, options: CompatibilityOptions): EngineResult<Output.SortedId>
  buildSortedWithWorkspace(compound: CompoundId, options: CompatibilityOptions, policy: WorkspacePolicy): EngineResult<Output.SortedId>
  compoundDocument(compound: CompoundId): EngineResult<Output.CompoundDocument>
  compoundWorkspacePolicy(compound: CompoundId): EngineResult<Output.WorkspacePolicy>
  editorialDocument(id: EditorialId): EngineResult<Output.EditorialDocument>
  editorialStageBytes(document: DocumentId): EngineResult<Output.SafeInteger>
  evictResources(document: DocumentId, resourceIds: Array<string>): EngineResult<null>
  forkCompound(compound: CompoundId): EngineResult<Output.CompoundId>
  hubDocument(id: HubId): EngineResult<Output.HubDocument>
  inspect(document: DocumentId, options: InspectOptions): EngineResult<Output.Inspection>
  mappedDocument(id: MappedId): EngineResult<Output.MappedDocument>
  modify(id: CompoundId, request: ModifyRequest): EngineResult<Output.ArtifactSet>
  open(bytes: Uint8Array, manifest: OpenResources, limits: Limits): EngineResult<Output.DocumentId>
  packageMetadata(document: DocumentId): EngineResult<Output.PackageMetadata>
  phaseDocument(stage: StageRef): EngineResult<Output.PhaseDocument>
  preparePandoc(mapped: MappedId, target: ProjectionTarget): EngineResult<Output.ProjectionPreparation>
  projectHubProperties(id: TaggedId, options: CompatibilityOptions): EngineResult<Output.HubDraft>
  projectHubPropertiesWithFontmaps(id: TaggedId, options: CompatibilityOptions, fontmaps: Array<FontMap>): EngineResult<Output.HubDraft>
  refuseImageDerivative(preparation: PreparationId, refusal: ImageDerivativeRefusal): EngineResult<null>
  release(document: DocumentId): EngineResult<null>
  releaseStage(stage: StageRef): EngineResult<null>
  resolvedSource(sorted: SortedId): EngineResult<Output.ResolvedSource>
  resourceRequirements(stage: StageRef, operation: OperationSpec): EngineResult<Array<Output.ResourceNeed>>
  sourceBytes(document: DocumentId): EngineResult<Array<number>>
  sourcePart(document: DocumentId, path: string): EngineResult<Array<number>>
  styles(hub: HubId, request: StyleExportRequest): EngineResult<Output.ArtifactSet>
  supplyImageDerivative(preparation: PreparationId, supplement: ImageDerivativeSupplement): EngineResult<Output.ImageDerivativeReceipt>
  supplyResource(document: DocumentId, supplied: SuppliedResource): EngineResult<null>
  taggedDocument(id: TaggedId): EngineResult<Output.TaggedDocument>
  toDocBook(id: HubId, options: DocBookOptions): EngineResult<Output.ArtifactSet>
  toHub(id: TaggedId, options: CompatibilityOptions): EngineResult<Output.HubId>
  toPandoc(id: PreparationId, supplements: Array<MathSupplement>): EngineResult<Output.PandocProjection>
  toTagged(sorted: SortedId, options: CompatibilityOptions): EngineResult<Output.TaggedId>
  xmlPart(document: DocumentId, path: string): EngineResult<Output.XmlArena>
}

export const operationNames = ["analyzeLists","applyMapping","applyMappingWith","applyPhasePatch","artifacts","beforeWorkspaceFilter","buildCompound","buildEditorial","buildSorted","buildSortedWithWorkspace","compoundDocument","compoundWorkspacePolicy","editorialDocument","editorialStageBytes","evictResources","forkCompound","hubDocument","inspect","mappedDocument","modify","open","packageMetadata","phaseDocument","preparePandoc","projectHubProperties","projectHubPropertiesWithFontmaps","refuseImageDerivative","release","releaseStage","resolvedSource","resourceRequirements","sourceBytes","sourcePart","styles","supplyImageDerivative","supplyResource","taggedDocument","toDocBook","toHub","toPandoc","toTagged","xmlPart"] as const

export interface ContractTypes {
  AdditionalSource: AdditionalSource
  Artifact: Artifact
  ArtifactKind: ArtifactKind
  ArtifactRequest: ArtifactRequest
  ArtifactSet: ArtifactSet
  AssemblyManifest: AssemblyManifest
  BasedOn: BasedOn
  CalsColumn: CalsColumn
  CalsEntry: CalsEntry
  CalsFileReference: CalsFileReference
  CalsRow: CalsRow
  CalsSection: CalsSection
  CalsTable: CalsTable
  CompatibilityOptions: CompatibilityOptions
  CompoundDocument: CompoundDocument
  CompoundEdit: CompoundEdit
  CompoundId: CompoundId
  CompoundNode: CompoundNode
  ContentField: ContentField
  DecodedRange: DecodedRange
  DefinitionRelation: DefinitionRelation
  Diagnostic: Diagnostic
  DocBookMediaReference: DocBookMediaReference
  DocBookOptions: DocBookOptions
  DocumentId: DocumentId
  EditorialDocument: EditorialDocument
  EditorialEvent: EditorialEvent
  EditorialId: EditorialId
  EditorialMedia: EditorialMedia
  EditorialParagraph: EditorialParagraph
  EditorialProfile: EditorialProfile
  EditorialRun: EditorialRun
  EditorialTextDefaults: EditorialTextDefaults
  EffectiveOptions: EffectiveOptions
  EmbeddedMedia: EmbeddedMedia
  EngineError: EngineError
  EquationContent: EquationContent
  EquationInput: EquationInput
  ExcludedNumbering: ExcludedNumbering
  ExpandedName: ExpandedName
  FileRefFragment: FileRefFragment
  FixedLayout: FixedLayout
  FontMap: FontMap
  GeneratedNumberPolicy: GeneratedNumberPolicy
  Handle: Handle
  HubDocument: HubDocument
  HubDraft: HubDraft
  HubEquation: HubEquation
  HubId: HubId
  HubIndexCrossReference: HubIndexCrossReference
  HubIndexTerm: HubIndexTerm
  HubMathField: HubMathField
  HubMedia: HubMedia
  HubProperties: HubProperties
  HubPropertyNode: HubPropertyNode
  HubReference: HubReference
  HubReferences: HubReferences
  HubRule: HubRule
  IdmlSpacePolicy: IdmlSpacePolicy
  ImageColorTransform: ImageColorTransform
  ImageConversionPolicy: ImageConversionPolicy
  ImageConversionRecipe: ImageConversionRecipe
  ImageConversionRequest: ImageConversionRequest
  ImageDerivativeReceipt: ImageDerivativeReceipt
  ImageDerivativeRefusal: ImageDerivativeRefusal
  ImageDerivativeRefusalReason: ImageDerivativeRefusalReason
  ImageDerivativeSupplement: ImageDerivativeSupplement
  IndexPageMarker: IndexPageMarker
  IndexTopic: IndexTopic
  InspectOptions: InspectOptions
  Inspection: Inspection
  Limits: Limits
  ListAnalysis: ListAnalysis
  ListBlock: ListBlock
  ListContainer: ListContainer
  ListMarker: ListMarker
  Locator: Locator
  MappedDocument: MappedDocument
  MappedId: MappedId
  MappedParagraph: MappedParagraph
  MappedRun: MappedRun
  MappingProfile: MappingProfile
  MappingRequest: MappingRequest
  MappingRule: MappingRule
  MappingTarget: MappingTarget
  MarkerDisposition: MarkerDisposition
  MathConversionStatus: MathConversionStatus
  MathDisplay: MathDisplay
  MathMlResult: MathMlResult
  MathOccurrence: MathOccurrence
  MathOptions: MathOptions
  MathRequest: MathRequest
  MathSnapshot: MathSnapshot
  MathSourceKind: MathSourceKind
  MathSpaceHandling: MathSpaceHandling
  MathStage: MathStage
  MathSupplement: MathSupplement
  MediaDimensions: MediaDimensions
  MediaMatch: MediaMatch
  MediaOrigin: MediaOrigin
  MediaPlaceholder: MediaPlaceholder
  MediaPlacement: MediaPlacement
  MediaResource: MediaResource
  MediaVariant: MediaVariant
  ModifyExport: ModifyExport
  ModifyRequest: ModifyRequest
  NamespaceDeclaration: NamespaceDeclaration
  NativeNote: NativeNote
  NestedApplication: NestedApplication
  NoteBlock: NoteBlock
  NoteContent: NoteContent
  NoteKind: NoteKind
  NumberDelimiter: NumberDelimiter
  NumberStyle: NumberStyle
  NumberingConstituent: NumberingConstituent
  NumberingScope: NumberingScope
  OffsetUnit: OffsetUnit
  OmissionScope: OmissionScope
  OmitGeneratedNumber: OmitGeneratedNumber
  OpenResources: OpenResources
  OperationOutput: Output.OperationOutput
  OperationSpec: OperationSpec
  OrderedListAttributes: OrderedListAttributes
  OverridePolicy: OverridePolicy
  PackageMetadata: PackageMetadata
  PandocProjection: PandocProjection
  ParagraphBreak: ParagraphBreak
  ParagraphConstituent: ParagraphConstituent
  ParagraphMathToolsRange: ParagraphMathToolsRange
  ParagraphStyleEdit: ParagraphStyleEdit
  PartMetadata: PartMetadata
  PartReference: PartReference
  PhaseChanges: PhaseChanges
  PhaseData: PhaseData
  PhaseDocument: PhaseDocument
  PhasePatch: PhasePatch
  PositiveLimit: PositiveLimit
  PreparationId: PreparationId
  ProjectionCapability: ProjectionCapability
  ProjectionFormat: ProjectionFormat
  ProjectionIndexPlacement: ProjectionIndexPlacement
  ProjectionMetadata: ProjectionMetadata
  ProjectionOutputCapability: ProjectionOutputCapability
  ProjectionParagraph: ProjectionParagraph
  ProjectionParagraphOrigin: ProjectionParagraphOrigin
  ProjectionPreparation: ProjectionPreparation
  ProjectionReceipt: ProjectionReceipt
  ProjectionRepresentation: ProjectionRepresentation
  ProjectionResource: ProjectionResource
  ProjectionRunOrigin: ProjectionRunOrigin
  ProjectionTarget: ProjectionTarget
  PropertyInventory: PropertyInventory
  PropertyOutcome: PropertyOutcome
  PropertyTrace: PropertyTrace
  PsdComposite: PsdComposite
  PsdCompositeMode: PsdCompositeMode
  QualifiedStyle: QualifiedStyle
  QuoteType: QuoteType
  RawContract: RawContract
  ReferenceEdge: ReferenceEdge
  ReferenceGraph: ReferenceGraph
  ReferenceNode: ReferenceNode
  ReferencePolicy: ReferencePolicy
  ReferenceTarget: ReferenceTarget
  ReferenceUse: ReferenceUse
  RelationKind: RelationKind
  RequiredResources: RequiredResources
  ResolutionEffects: ResolutionEffects
  ResolvedFrame: ResolvedFrame
  ResolvedMathToolsField: ResolvedMathToolsField
  ResolvedNode: ResolvedNode
  ResolvedParagraph: ResolvedParagraph
  ResolvedRun: ResolvedRun
  ResolvedSource: ResolvedSource
  ResourceCode: ResourceCode
  ResourceEntry: ResourceEntry
  ResourceId: ResourceId
  ResourceManifest: ResourceManifest
  ResourceNeed: ResourceNeed
  ResourcePurpose: ResourcePurpose
  RunKind: RunKind
  SafeInteger: SafeInteger
  SemanticList: SemanticList
  Severity: Severity
  SoftHyphenPolicy: SoftHyphenPolicy
  SortedId: SortedId
  SourceContext: SourceContext
  SourceLink: SourceLink
  SourceRef: SourceRef
  SourceRelation: SourceRelation
  SourceXmlTag: SourceXmlTag
  StageRef: StageRef
  StyleCategory: StyleCategory
  StyleDescription: StyleDescription
  StyleExportKind: StyleExportKind
  StyleExportRequest: StyleExportRequest
  StyleKey: StyleKey
  StyleMappingRule: StyleMappingRule
  StyleOperation: StyleOperation
  StyleProperty: StyleProperty
  StylePropertyRepresentation: StylePropertyRepresentation
  StyleUsage: StyleUsage
  SuppliedResource: SuppliedResource
  TableCell: TableCell
  TableColumn: TableColumn
  TableMediaAlternative: TableMediaAlternative
  TableModel: TableModel
  TableRow: TableRow
  TableSection: TableSection
  TableVariant: TableVariant
  TagOrigin: TagOrigin
  TaggedAttachment: TaggedAttachment
  TaggedAttribute: TaggedAttribute
  TaggedAttributeEdit: TaggedAttributeEdit
  TaggedDocument: TaggedDocument
  TaggedId: TaggedId
  TaggedMathToolsField: TaggedMathToolsField
  TaggedNode: TaggedNode
  TaggedRunRef: TaggedRunRef
  TransformCall: TransformCall
  TransformParameter: TransformParameter
  TransformParameters: TransformParameters
  Versions: Versions
  WorkspaceBoundary: WorkspaceBoundary
  WorkspaceDecision: WorkspaceDecision
  WorkspaceObject: WorkspaceObject
  WorkspacePolicy: WorkspacePolicy
  WorkspaceReason: WorkspaceReason
  XmlArena: XmlArena
  XmlAttribute: XmlAttribute
  XmlNode: XmlNode
}
export { isContract } from './validation.js'
