//! Each entry is checked by the call to the native method. The same entries describe
//! the arguments and result of the generated TypeScript interface and validators.
macro_rules! operations {
    ($consumer:ident) => {
        $consumer! {
            packageMetadata = package_metadata(document: DocumentId) -> &PackageMetadata [document];
            sourceBytes = source_bytes(document: DocumentId) -> &[u8] [document];
            sourcePart = source_part(document: DocumentId, path: String) -> &[u8] [document, &path];
            xmlPart = xml_part(document: DocumentId, path: String) -> &XmlArena [document, &path];
            inspect = inspect(document: DocumentId, options: InspectOptions) -> Inspection [document, options];
            buildCompound = build_compound(document: DocumentId, options: CompatibilityOptions) -> CompoundId [document, options];
            forkCompound = fork_compound(compound: CompoundId) -> CompoundId [compound];
            compoundDocument = compound_document(compound: CompoundId) -> &CompoundDocument [compound];
            compoundWorkspacePolicy = compound_workspace_policy(compound: CompoundId) -> WorkspacePolicy [compound];
            beforeWorkspaceFilter = before_workspace_filter(compound: CompoundId, options: CompatibilityOptions) -> WorkspaceBoundary [compound, options];
            buildSorted = build_sorted(compound: CompoundId, options: CompatibilityOptions) -> SortedId [compound, options];
            buildSortedWithWorkspace = build_sorted_with_workspace(compound: CompoundId, options: CompatibilityOptions, policy: WorkspacePolicy) -> SortedId [compound, options, &policy];
            resolvedSource = resolved_source(sorted: SortedId) -> &ResolvedSource [sorted];
            toTagged = to_tagged(sorted: SortedId, options: CompatibilityOptions) -> TaggedId [sorted, options];
            taggedDocument = tagged_document(id: TaggedId) -> &TaggedDocument [id];
            projectHubProperties = project_hub_properties(id: TaggedId, options: CompatibilityOptions) -> HubDraft [id, &options];
            projectHubPropertiesWithFontmaps = project_hub_properties_with_fontmaps(id: TaggedId, options: CompatibilityOptions, fontmaps: Vec<FontMap>) -> HubDraft [id, &options, &fontmaps];
            toHub = to_hub(id: TaggedId, options: CompatibilityOptions) -> HubId [id, options];
            buildEditorial = build_editorial(document: DocumentId, profile: EditorialProfile) -> EditorialId [document, profile];
            editorialDocument = editorial_document(id: EditorialId) -> &EditorialDocument [id];
            applyMappingWith = apply_mapping_with(id: EditorialId, request: MappingRequest) -> MappedId [id, request];
            applyMapping = apply_mapping(id: EditorialId, profile: MappingProfile) -> MappedId [id, profile];
            mappedDocument = mapped_document(id: MappedId) -> &MappedDocument [id];
            analyzeLists = analyze_lists(id: MappedId, omit: Vec<OmitGeneratedNumber>) -> ListAnalysis [id, &omit];
            preparePandoc = prepare_pandoc(mapped: MappedId, target: ProjectionTarget) -> ProjectionPreparation [mapped, target];
            supplyImageDerivative = supply_image_derivative(preparation: PreparationId, supplement: ImageDerivativeSupplement) -> ImageDerivativeReceipt [preparation, supplement];
            refuseImageDerivative = refuse_image_derivative(preparation: PreparationId, refusal: ImageDerivativeRefusal) -> () [preparation, refusal];
            toPandoc = to_pandoc(id: PreparationId, supplements: Vec<MathSupplement>) -> PandocProjection [id, supplements];
            editorialStageBytes = editorial_stage_bytes(document: DocumentId) -> SafeInteger [document];
            toDocBook = to_docbook(id: HubId, options: DocBookOptions) -> ArtifactSet [id, options];
            styles = styles(hub: HubId, request: StyleExportRequest) -> ArtifactSet [hub, request];
            hubDocument = hub_document(id: HubId) -> &HubDocument [id];
            artifacts = artifacts(stage: StageRef, request: ArtifactRequest) -> ArtifactSet [stage, request];
            resourceRequirements = resource_requirements(stage: StageRef, operation: OperationSpec) -> Vec<ResourceNeed> [stage, operation];
            supplyResource = supply_resource(document: DocumentId, supplied: SuppliedResource) -> () [document, supplied];
            evictResources = evict_resources(document: DocumentId, resource_ids: Vec<ResourceId>) -> () [document, resource_ids];
            release = release(document: DocumentId) -> () [document];
            releaseStage = release_stage(stage: StageRef) -> () [stage];
            phaseDocument = phase_document(stage: StageRef) -> PhaseDocument<'_> [stage];
            applyPhasePatch = apply_phase_patch(stage: StageRef, patch: PhasePatch) -> StageRef [stage, patch];
            modify = modify(id: CompoundId, request: ModifyRequest) -> ArtifactSet [id, request];
        }
    };
}
