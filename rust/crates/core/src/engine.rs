use crate::{compound::options_for_compound, package::Package, styles, *};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicU64, Ordering},
};

// This identifies a document lifetime within the runtime. It is never used as source provenance.
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

impl StageRef {
    fn handle(self) -> Handle {
        match self {
            Self::Document(v) => v.0,
            Self::Compound(v) => v.0,
            Self::Sorted(v) => v.0,
            Self::Tagged(v) => v.0,
            Self::Hub(v) => v.0,
            Self::Editorial(v) => v.0,
            Self::Mapped(v) => v.0,
            Self::Preparation(v) => v.0,
        }
    }
    fn document(self) -> DocumentId {
        DocumentId(Handle {
            session: self.handle().session,
            slot: SafeInteger::try_from(0).unwrap(),
        })
    }
}

#[derive(Default)]
struct Stages {
    children: BTreeMap<StageRef, BTreeSet<StageRef>>,
    next_slot: u64,
}
impl Stages {
    /// Issue a new typed stage only after validating its live parent, prior to publishing it.
    fn insert(
        &mut self,
        session: SafeInteger,
        parent: Option<StageRef>,
        create: impl FnOnce(Handle) -> StageRef,
    ) -> Result<StageRef, EngineError> {
        if let Some(p) = parent {
            if p.handle().session != session || !self.children.contains_key(&p) {
                return Err(EngineError::handle());
            }
        }
        let slot = self
            .next_slot
            .try_into()
            .map_err(|_| EngineError::limit("Session stage identifiers"))?;
        let child = create(Handle { session, slot });
        if matches!(child, StageRef::Document(_)) != parent.is_none()
            || (parent.is_none() && !self.children.is_empty())
        {
            return Err(EngineError::handle());
        }
        if let Some(p) = parent {
            self.children
                .get_mut(&p)
                .expect("validated parent")
                .insert(child);
        }
        self.children.insert(child, BTreeSet::new());
        self.next_slot += 1;
        Ok(child)
    }
    fn release(&mut self, root: StageRef) -> Result<Vec<StageRef>, EngineError> {
        if matches!(root, StageRef::Document(_)) || !self.children.contains_key(&root) {
            return Err(EngineError::handle());
        }
        let mut released = Vec::new();
        let mut pending = vec![root];
        while let Some(stage) = pending.pop() {
            if let Some(children) = self.children.remove(&stage) {
                pending.extend(children);
                released.push(stage);
            }
        }
        for children in self.children.values_mut() {
            if children.remove(&root) {
                break;
            }
        }
        Ok(released)
    }
}
#[path = "extensions.rs"]
mod extensions;
#[path = "modify.rs"]
mod modify;
pub use modify::{RustTransform, TransformContext};

struct Document {
    variants: BTreeMap<CompoundId, Package>,
    policies: BTreeMap<CompoundId, WorkspacePolicy>,
    patched: BTreeSet<StageRef>,
    package: Package,
    cache: resources::Cache,
    stages: Stages,
    compounds: BTreeMap<CompoundId, CompoundDocument>,
    sorted: BTreeMap<SortedId, ResolvedSource>,
    tagged: BTreeMap<TaggedId, TaggedDocument>,
    hubs: BTreeMap<HubId, HubDocument>,
    editorial: BTreeMap<EditorialId, EditorialDocument>,
    mapped: BTreeMap<MappedId, MappedDocument>,
    preparations: BTreeMap<PreparationId, editorial::projection::Prepared>,
    /// Internally built compounds are collected when their last exposed child is released.
    editorial_compounds: BTreeSet<CompoundId>,
    editorial_charges: BTreeMap<StageRef, u64>,
    editorial_bytes: u64,
}
impl Document {
    fn compound_package(&self, id: CompoundId) -> &Package {
        self.variants.get(&id).unwrap_or(&self.package)
    }
    fn stage_package(&self, stage: StageRef) -> &Package {
        let compound = match stage {
            StageRef::Compound(id) => id,
            StageRef::Sorted(id) => self.sorted[&id].workspace.compound,
            StageRef::Tagged(id) => self.sorted[&self.tagged[&id].sorted].workspace.compound,
            StageRef::Hub(id) => {
                self.sorted[&self.tagged[&self.hubs[&id].draft.tagged].sorted]
                    .workspace
                    .compound
            }
            _ => return &self.package,
        };
        self.compound_package(compound)
    }

    fn validate_request(&self, stage: StageRef, req: &ArtifactRequest) -> Result<(), EngineError> {
        if !self.stages.children.contains_key(&stage) {
            return Err(EngineError::handle());
        }
        let invalid = || {
            EngineError::new(
                "invalid_artifact_request",
                "artifacts",
                "Unsupported output, repeated output or invalid report metadata",
            )
        };
        if req.outputs.is_empty() || req.outputs.len() > 9 {
            return Err(invalid());
        }
        let mut seen = BTreeSet::new();
        for &k in &req.outputs {
            if !seen.insert(k)
                || !matches!(
                    (stage, k),
                    (
                        StageRef::Hub(_),
                        ArtifactKind::HubXml
                            | ArtifactKind::HubText
                            | ArtifactKind::HubWithoutSrcpath
                            | ArtifactKind::Media
                    ) | (
                        StageRef::Compound(_),
                        ArtifactKind::CompoundXml | ArtifactKind::Statistics
                    ) | (
                        StageRef::Sorted(_),
                        ArtifactKind::SortedXml | ArtifactKind::SortedPreview
                    ) | (StageRef::Tagged(_), ArtifactKind::TaggedXml)
                )
            {
                return Err(invalid());
            }
        }
        if let Some(v) = &req.statistics_instant
            && (!seen.contains(&ArtifactKind::Statistics) || !hub::reports::valid_instant(v))
        {
            return Err(invalid());
        }
        for v in [
            &req.source_context.basename,
            &req.source_context.archive_dir_uri,
        ]
        .into_iter()
        .flatten()
        {
            if v.len() as u64 > self.package.metadata.limits.max_artifact_bytes.get()
                || v.chars().any(|c| !::xml::common::is_xml10_char(c))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Engine {
    transforms: BTreeMap<(String, String), Box<dyn RustTransform>>,
    documents: BTreeMap<DocumentId, Document>,
}
impl Engine {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn open(
        &mut self,
        bytes: &[u8],
        manifest: ResourceManifest,
        limits: Limits,
    ) -> EngineResult<DocumentId> {
        self.open_with_resources(bytes, OpenResources::Manifest(manifest), limits)
    }

    pub fn open_with_resources(
        &mut self,
        bytes: &[u8],
        resources: OpenResources,
        limits: Limits,
    ) -> EngineResult<DocumentId> {
        let package = Package::read(bytes, resources, limits)?;
        let sequence = NEXT_SESSION
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                (v <= MAX_SAFE_INTEGER).then(|| v + 1)
            })
            .map_err(|_| EngineError::limit("Session identifiers"))?;
        let session = sequence
            .try_into()
            .map_err(|_| EngineError::limit("Session identifiers"))?;
        let mut stages = Stages::default();
        let StageRef::Document(id) =
            stages.insert(session, None, |h| StageRef::Document(DocumentId(h)))?
        else {
            unreachable!()
        };
        self.documents.insert(
            id,
            Document {
                variants: BTreeMap::new(),
                policies: BTreeMap::new(),
                patched: BTreeSet::new(),
                cache: resources::Cache::new(&package.metadata.manifest),
                package,
                stages,
                compounds: BTreeMap::new(),
                sorted: BTreeMap::new(),
                tagged: BTreeMap::new(),
                hubs: BTreeMap::new(),
                editorial: BTreeMap::new(),
                mapped: BTreeMap::new(),
                preparations: BTreeMap::new(),
                editorial_compounds: BTreeSet::new(),
                editorial_charges: BTreeMap::new(),
                editorial_bytes: 0,
            },
        );
        Ok(OperationOutput::new(id))
    }
    fn package(&self, document: DocumentId) -> Result<&Package, EngineError> {
        self.documents
            .get(&document)
            .map(|d| &d.package)
            .ok_or_else(EngineError::handle)
    }
    pub fn package_metadata(&self, document: DocumentId) -> EngineResult<&PackageMetadata> {
        Ok(OperationOutput::new(
            self.package(document)?.metadata.as_ref(),
        ))
    }
    pub fn source_bytes(&self, document: DocumentId) -> EngineResult<&[u8]> {
        Ok(OperationOutput::new(&self.package(document)?.source))
    }
    pub fn source_part(&self, document: DocumentId, path: &str) -> EngineResult<&[u8]> {
        self.package(document)?
            .parts
            .get(path)
            .map(|v| OperationOutput::new(v.as_slice()))
            .ok_or_else(|| EngineError::input("Unknown package part").in_part(path))
    }
    pub fn xml_part(&self, document: DocumentId, path: &str) -> EngineResult<&XmlArena> {
        self.package(document)?
            .xml
            .get(path)
            .map(|v| OperationOutput::new(v.as_ref()))
            .ok_or_else(|| EngineError::input("Unknown XML part").in_part(path))
    }
    pub fn inspect(
        &self,
        document: DocumentId,
        options: InspectOptions,
    ) -> EngineResult<Inspection> {
        let package = self.package(document)?;
        let effective = options_for_compound(&options.compatibility)?;
        let compound =
            CompoundDocument::assemble(package, options.compatibility.clone(), effective)?;
        styles::inspect(package, &compound, options, None)
    }
    pub fn build_compound(
        &mut self,
        document: DocumentId,
        options: CompatibilityOptions,
    ) -> EngineResult<CompoundId> {
        self.assemble_stage(document, options, None)
    }
    fn assemble_stage(
        &mut self,
        document: DocumentId,
        options: CompatibilityOptions,
        construction_limit: Option<u64>,
    ) -> EngineResult<CompoundId> {
        let state = self
            .documents
            .get_mut(&document)
            .ok_or_else(EngineError::handle)?;
        let effective = options_for_compound(&options)?;
        let compound = CompoundDocument::assemble_with_limit(
            &state.package,
            options,
            effective,
            construction_limit,
        )?;
        let StageRef::Compound(id) = state.stages.insert(
            document.0.session,
            Some(StageRef::Document(document)),
            |h| StageRef::Compound(CompoundId(h)),
        )?
        else {
            unreachable!()
        };
        state.compounds.insert(id, compound);
        Ok(OperationOutput::new(id))
    }
    /// Borrow the assembled model. Its nodes reference the immutable arenas exposed by `xml_part`.
    pub fn compound_document(&self, compound: CompoundId) -> EngineResult<&CompoundDocument> {
        self.documents
            .get(&StageRef::Compound(compound).document())
            .and_then(|state| state.compounds.get(&compound))
            .map(OperationOutput::new)
            .ok_or_else(EngineError::handle)
    }
    /// Explicit decisions attached to this exact compound, including an empty default policy.
    pub fn compound_workspace_policy(&self, compound: CompoundId) -> EngineResult<WorkspacePolicy> {
        let state = self
            .documents
            .get(&StageRef::Compound(compound).document())
            .filter(|state| state.compounds.contains_key(&compound))
            .ok_or_else(EngineError::handle)?;
        let policy = state
            .policies
            .get(&compound)
            .cloned()
            .unwrap_or_else(|| WorkspacePolicy {
                compound,
                generation: compound.0.slot,
                decisions: vec![],
            });
        Ok(OperationOutput::new(policy))
    }
    pub fn before_workspace_filter(
        &self,
        compound: CompoundId,
        options: CompatibilityOptions,
    ) -> EngineResult<WorkspaceBoundary> {
        let view = self.compound_document(compound)?.value;
        let state = &self.documents[&StageRef::Compound(compound).document()];
        let package = state.compound_package(compound);
        resolve::before_filter(
            view,
            &resolve::ResolveOptions {
                package,
                compound_id: compound,
                requested: &options,
                policy: state.policies.get(&compound),
            },
        )
    }
    pub fn build_sorted(
        &mut self,
        compound: CompoundId,
        options: CompatibilityOptions,
    ) -> EngineResult<SortedId> {
        self.sort(compound, options, None)
    }
    pub fn build_sorted_with_workspace(
        &mut self,
        compound: CompoundId,
        options: CompatibilityOptions,
        policy: &WorkspacePolicy,
    ) -> EngineResult<SortedId> {
        self.sort(compound, options, Some(policy))
    }
    fn sort(
        &mut self,
        compound: CompoundId,
        options: CompatibilityOptions,
        policy: Option<&WorkspacePolicy>,
    ) -> EngineResult<SortedId> {
        let state = self
            .documents
            .get_mut(&StageRef::Compound(compound).document())
            .ok_or_else(EngineError::handle)?;
        let view = state
            .compounds
            .get(&compound)
            .ok_or_else(EngineError::handle)?;
        let sorted = resolve::resolve_source(
            view,
            &resolve::ResolveOptions {
                package: state.compound_package(compound),
                compound_id: compound,
                requested: &options,
                policy: policy.or_else(|| state.policies.get(&compound)),
            },
            state.package.metadata.limits.max_artifact_bytes.get(),
        )?;
        let diagnostics = sorted.diagnostics.clone();
        let StageRef::Sorted(id) = state.stages.insert(
            compound.0.session,
            Some(StageRef::Compound(compound)),
            |h| StageRef::Sorted(SortedId(h)),
        )?
        else {
            unreachable!()
        };
        state.sorted.insert(id, sorted);
        let mut out = OperationOutput::new(id);
        out.diagnostics = diagnostics;
        Ok(out)
    }
    pub fn resolved_source(&self, sorted: SortedId) -> EngineResult<&ResolvedSource> {
        self.documents
            .get(&StageRef::Sorted(sorted).document())
            .and_then(|state| state.sorted.get(&sorted))
            .map(OperationOutput::new)
            .ok_or_else(EngineError::handle)
    }
    pub fn to_tagged(
        &mut self,
        sorted: SortedId,
        options: CompatibilityOptions,
    ) -> EngineResult<TaggedId> {
        let state = self
            .documents
            .get_mut(&StageRef::Sorted(sorted).document())
            .ok_or_else(EngineError::handle)?;
        let source = state.sorted.get(&sorted).ok_or_else(EngineError::handle)?;
        let compound = &state.compounds[&source.workspace.compound];
        let model = resolve::tagging::build(
            sorted,
            source,
            compound,
            state.compound_package(source.workspace.compound),
            options,
        )?;
        let StageRef::Tagged(id) =
            state
                .stages
                .insert(sorted.0.session, Some(StageRef::Sorted(sorted)), |h| {
                    StageRef::Tagged(TaggedId(h))
                })?
        else {
            unreachable!()
        };
        state.tagged.insert(id, model);
        Ok(OperationOutput::new(id))
    }
    pub fn tagged_document(&self, id: TaggedId) -> EngineResult<&TaggedDocument> {
        self.documents
            .get(&StageRef::Tagged(id).document())
            .and_then(|s| s.tagged.get(&id))
            .map(OperationOutput::new)
            .ok_or_else(EngineError::handle)
    }
    /// Project the property stage while retaining its live tagged, resolved and source arenas.
    pub fn project_hub_properties(
        &self,
        id: TaggedId,
        options: &CompatibilityOptions,
    ) -> EngineResult<HubDraft> {
        self.hub_draft(id, options, false, &[])
    }
    pub fn project_hub_properties_with_fontmaps(
        &self,
        id: TaggedId,
        options: &CompatibilityOptions,
        fontmaps: &[FontMap],
    ) -> EngineResult<HubDraft> {
        self.hub_draft(id, options, false, fontmaps)
    }
    fn hub_draft(
        &self,
        id: TaggedId,
        options: &CompatibilityOptions,
        preflight: bool,
        fontmaps: &[FontMap],
    ) -> EngineResult<HubDraft> {
        let state = self
            .documents
            .get(&StageRef::Tagged(id).document())
            .ok_or_else(EngineError::handle)?;
        let tagged = state.tagged.get(&id).ok_or_else(EngineError::handle)?;
        let sorted = &state.sorted[&tagged.sorted];
        let compound = &state.compounds[&sorted.workspace.compound];
        hub::project_hub_properties(
            id,
            tagged,
            options,
            compound,
            sorted,
            state.compound_package(sorted.workspace.compound),
            (&state.cache, preflight),
            fontmaps,
        )
    }
    pub fn to_hub(&mut self, id: TaggedId, options: CompatibilityOptions) -> EngineResult<HubId> {
        let draft = self.hub_draft(id, &options, false, &[])?;
        let state = self
            .documents
            .get_mut(&StageRef::Tagged(id).document())
            .ok_or_else(EngineError::handle)?;
        let tagged = &state.tagged[&id];
        let sorted = &state.sorted[&tagged.sorted];
        let compound = &state.compounds[&sorted.workspace.compound];
        let hub = hub::cleanup::finalize(
            draft,
            tagged,
            sorted,
            compound,
            state.compound_package(sorted.workspace.compound),
        )?;
        let diagnostics = hub.diagnostics.clone();
        let StageRef::Hub(h) =
            state
                .stages
                .insert(id.0.session, Some(StageRef::Tagged(id)), |h| {
                    StageRef::Hub(HubId(h))
                })?
        else {
            unreachable!()
        };
        state.hubs.insert(h, hub);
        let mut result = OperationOutput::new(h);
        result.diagnostics = diagnostics;
        Ok(result)
    }
    pub fn build_editorial(
        &mut self,
        document: DocumentId,
        profile: EditorialProfile,
    ) -> EngineResult<EditorialId> {
        let options = profile.options()?;
        let state = self
            .documents
            .get(&document)
            .ok_or_else(EngineError::handle)?;
        let limit = state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        let compound = self
            .assemble_stage(document, options.clone(), Some(limit))?
            .value;
        let state = self
            .documents
            .get_mut(&document)
            .ok_or_else(EngineError::handle)?;
        let result = (|| {
            let c = &state.compounds[&compound];
            let compound_bytes = editorial::size(c, limit)?;
            let mut available = limit - compound_bytes;
            let resolved = resolve::resolve_source(
                c,
                &resolve::ResolveOptions {
                    compound_id: compound,
                    package: &state.package,
                    requested: &options,
                    policy: None,
                },
                available,
            )?;
            available -= editorial::size(&resolved, available)?;
            let inspection = styles::inspect(
                &state.package,
                c,
                InspectOptions {
                    compatibility: options,
                },
                Some(available),
            )?
            .value
            .styles;
            available -= editorial::size(&inspection, available)?;
            let view =
                editorial::select(c, &state.package, resolved, profile, inspection, available)?;
            let bytes = editorial::size(&view, limit - compound_bytes)?;
            let diagnostics = view.diagnostics.clone();
            let StageRef::Editorial(id) = state.stages.insert(
                document.0.session,
                Some(StageRef::Compound(compound)),
                |h| StageRef::Editorial(EditorialId(h)),
            )?
            else {
                unreachable!()
            };
            state.editorial.insert(id, view);
            state.editorial_bytes += bytes + compound_bytes;
            state.editorial_compounds.insert(compound);
            state
                .editorial_charges
                .insert(StageRef::Compound(compound), compound_bytes);
            state
                .editorial_charges
                .insert(StageRef::Editorial(id), bytes);
            Ok(OperationOutput {
                value: id,
                versions: Versions::default(),
                diagnostics,
            })
        })();
        if result.is_err() {
            self.release_stage(StageRef::Compound(compound))?;
        }
        result
    }
    pub fn editorial_document(&self, id: EditorialId) -> EngineResult<&EditorialDocument> {
        self.documents
            .get(&StageRef::Editorial(id).document())
            .and_then(|d| d.editorial.get(&id))
            .map(OperationOutput::new)
            .ok_or_else(EngineError::handle)
    }
    pub fn apply_mapping(
        &mut self,
        id: EditorialId,
        profile: MappingProfile,
    ) -> EngineResult<MappedId> {
        self.map_editorial(id, profile, None)
    }

    pub fn apply_mapping_with(
        &mut self,
        id: EditorialId,
        request: MappingRequest,
    ) -> EngineResult<MappedId> {
        self.map_editorial(id, request.profile, Some(request.references))
    }

    fn map_editorial(
        &mut self,
        id: EditorialId,
        profile: MappingProfile,
        policy: Option<ReferencePolicy>,
    ) -> EngineResult<MappedId> {
        let state = self
            .documents
            .get_mut(&StageRef::Editorial(id).document())
            .ok_or_else(EngineError::handle)?;
        let e = state.editorial.get(&id).ok_or_else(EngineError::handle)?;
        let c = &state.compounds[&e.resolved.workspace.compound];
        let remaining =
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        let (view, diagnostics) =
            editorial::map(id, e, c, &state.package, profile, policy, remaining)?;
        let bytes = editorial::size(
            &view,
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes,
        )?;
        let StageRef::Mapped(mapped) =
            state
                .stages
                .insert(id.0.session, Some(StageRef::Editorial(id)), |h| {
                    StageRef::Mapped(MappedId(h))
                })?
        else {
            unreachable!()
        };
        state.mapped.insert(mapped, view);
        state.editorial_bytes += bytes;
        state
            .editorial_charges
            .insert(StageRef::Mapped(mapped), bytes);
        let mut result = OperationOutput::new(mapped);
        result.diagnostics = diagnostics;
        Ok(result)
    }
    pub fn mapped_document(&self, id: MappedId) -> EngineResult<&MappedDocument> {
        self.documents
            .get(&StageRef::Mapped(id).document())
            .and_then(|d| d.mapped.get(&id))
            .map(OperationOutput::new)
            .ok_or_else(EngineError::handle)
    }
    /// Inspect post-mapping list structure and occurrence-specific number decisions.
    pub fn analyze_lists(
        &self,
        id: MappedId,
        omit: &[OmitGeneratedNumber],
    ) -> EngineResult<ListAnalysis> {
        let m = self.mapped_document(id)?.value;
        let state = &self.documents[&StageRef::Mapped(id).document()];
        let e = &state.editorial[&m.editorial];
        let remaining =
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        let result = editorial::analyze(
            id,
            m,
            e,
            &state.compounds[&e.resolved.workspace.compound],
            &state.package,
            omit,
            remaining,
        )?;
        editorial::size(&result, remaining)?;
        Ok(OperationOutput::new(result))
    }
    fn pandoc_draft(
        &self,
        mapped: MappedId,
        target: ProjectionTarget,
        include_image_data: bool,
    ) -> Result<(editorial::projection::Prepared, Vec<Diagnostic>), EngineError> {
        let state = self
            .documents
            .get(&StageRef::Mapped(mapped).document())
            .ok_or_else(EngineError::handle)?;
        let m = state.mapped.get(&mapped).ok_or_else(EngineError::handle)?;
        let e = &state.editorial[&m.editorial];
        let remaining =
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        let id = PreparationId(Handle {
            session: mapped.0.session,
            slot: state
                .stages
                .next_slot
                .try_into()
                .map_err(|_| EngineError::limit("Preparation generation"))?,
        });
        editorial::projection::prepare(
            id,
            mapped,
            m,
            e,
            &state.compounds[&e.resolved.workspace.compound],
            &state.package,
            &state.cache,
            target,
            include_image_data,
            remaining,
        )
    }
    pub fn prepare_pandoc(
        &mut self,
        mapped: MappedId,
        target: ProjectionTarget,
    ) -> EngineResult<ProjectionPreparation> {
        let (mut prepared, diagnostics) = self.pandoc_draft(mapped, target, true)?;
        let id = prepared.public.id;
        let state = self
            .documents
            .get_mut(&StageRef::Mapped(mapped).document())
            .ok_or_else(EngineError::handle)?;
        let remaining =
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        let source_data = prepared
            .public
            .image_requests
            .iter_mut()
            .map(|request| request.source_data.take())
            .collect::<Vec<_>>();
        let charge = editorial::size(&prepared, remaining)?;
        let mut output = OperationOutput::new(prepared.public.clone());
        for (request, data) in output.value.image_requests.iter_mut().zip(source_data) {
            request.source_data = data;
        }
        output.diagnostics = diagnostics;
        let response = editorial::size(&output.value, remaining - charge)?;
        if !output.diagnostics.is_empty() {
            editorial::size(&output.diagnostics, remaining - charge - response)?;
        }
        let key = state
            .stages
            .insert(mapped.0.session, Some(StageRef::Mapped(mapped)), |h| {
                StageRef::Preparation(PreparationId(h))
            })?;
        debug_assert_eq!(key, StageRef::Preparation(id));
        state.preparations.insert(id, prepared);
        state.editorial_bytes += charge;
        state.editorial_charges.insert(key, charge);
        Ok(output)
    }
    /// Validate the PNG and its source/recipe binding, retaining only its receipt.
    /// Codec execution and verification of the claimed converter are host responsibilities.
    pub fn supply_image_derivative(
        &mut self,
        preparation: PreparationId,
        supplement: ImageDerivativeSupplement,
    ) -> EngineResult<ImageDerivativeReceipt> {
        let key = StageRef::Preparation(preparation);
        let state = self
            .documents
            .get_mut(&key.document())
            .ok_or_else(EngineError::handle)?;
        let prepared = state
            .preparations
            .get_mut(&preparation)
            .ok_or_else(EngineError::handle)?;
        let remaining =
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        let (receipt, mut left) =
            editorial::projection::validate_derivative(&prepared.public, &supplement, remaining)?;
        Self::record_image_outcome(
            state,
            preparation,
            receipt.index.get() as usize,
            editorial::projection::ImageDerivative::Verified(receipt.clone()),
            &mut left,
        )?;
        Ok(OperationOutput::new(receipt))
    }

    pub fn refuse_image_derivative(
        &mut self,
        preparation: PreparationId,
        refusal: ImageDerivativeRefusal,
    ) -> EngineResult<()> {
        let key = StageRef::Preparation(preparation);
        let state = self
            .documents
            .get_mut(&key.document())
            .ok_or_else(EngineError::handle)?;
        let prepared = state
            .preparations
            .get(&preparation)
            .ok_or_else(EngineError::handle)?;
        let index = editorial::projection::validate_image_refusal(&prepared.public, &refusal)?;
        let mut left =
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        Self::record_image_outcome(
            state,
            preparation,
            index,
            editorial::projection::ImageDerivative::Refused(refusal.reason),
            &mut left,
        )?;
        Ok(OperationOutput::new(()))
    }

    fn record_image_outcome(
        state: &mut Document,
        preparation: PreparationId,
        index: usize,
        outcome: editorial::projection::ImageDerivative,
        left: &mut u64,
    ) -> Result<(), EngineError> {
        let key = StageRef::Preparation(preparation);
        let slot = &mut state
            .preparations
            .get_mut(&preparation)
            .expect("live preparation")
            .image_derivatives[index];
        let outcome_size = editorial::size(&outcome, *left)?;
        crate::xml::charge(left, outcome_size, "Image derivative response")?;
        if let Some(previous) = slot {
            if previous != &outcome {
                return Err(EngineError::new(
                    "conflicting_image_derivative",
                    "media",
                    "A different outcome was already supplied for this image",
                ));
            }
        } else {
            // The slot already carries the four serialized bytes of null.
            let charge = outcome_size - 4;
            crate::xml::charge(left, charge, "Image derivative receipt")?;
            state.editorial_bytes += charge;
            *state
                .editorial_charges
                .get_mut(&key)
                .expect("live preparation charge") += charge;
            *slot = Some(outcome);
        }
        Ok(())
    }

    pub fn to_pandoc(
        &mut self,
        id: PreparationId,
        supplements: Vec<MathSupplement>,
    ) -> EngineResult<PandocProjection> {
        let state = self
            .documents
            .get(&StageRef::Preparation(id).document())
            .ok_or_else(EngineError::handle)?;
        let prepared = state
            .preparations
            .get(&id)
            .ok_or_else(EngineError::handle)?;
        let m = &state.mapped[&prepared.lists.mapped];
        let e = &state.editorial[&m.editorial];
        let remaining =
            state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        editorial::projection::finalize(
            prepared,
            m,
            e,
            &state.compounds[&e.resolved.workspace.compound],
            &state.package,
            supplements,
            remaining,
        )
    }
    /// Retained, canonical serialized bytes charged to the editorial projection budget.
    pub fn editorial_stage_bytes(&self, document: DocumentId) -> EngineResult<SafeInteger> {
        self.documents
            .get(&document)
            .map(|s| {
                OperationOutput::new(
                    s.editorial_bytes
                        .try_into()
                        .expect("bounded by document limit"),
                )
            })
            .ok_or_else(EngineError::handle)
    }
    pub fn to_docbook(&mut self, id: HubId, options: DocBookOptions) -> EngineResult<ArtifactSet> {
        let h = self.hub_document(id)?.value;
        let state = &self.documents[&StageRef::Hub(id).document()];
        let s = &state.sorted[&state.tagged[&h.draft.tagged].sorted];
        docbook::convert(h, &s.reference_graph, &options)
    }
    pub fn styles(&mut self, hub: HubId, request: StyleExportRequest) -> EngineResult<ArtifactSet> {
        style_exports::export(self.hub_document(hub)?.value, request)
    }
    pub fn hub_document(&self, id: HubId) -> EngineResult<&HubDocument> {
        self.documents
            .get(&StageRef::Hub(id).document())
            .and_then(|d| d.hubs.get(&id))
            .map(OperationOutput::new)
            .ok_or_else(EngineError::handle)
    }
    pub fn artifacts(
        &mut self,
        stage: StageRef,
        request: ArtifactRequest,
    ) -> EngineResult<ArtifactSet> {
        let state = self
            .documents
            .get(&stage.document())
            .ok_or_else(EngineError::handle)?;
        state.validate_request(stage, &request)?;
        let p = state.stage_package(stage);
        let mut remaining = p.metadata.limits.max_artifact_bytes.get();
        let mut result = vec![];
        let mut diagnostics = vec![];
        let options = match stage {
            StageRef::Hub(id) => {
                let h = &state.hubs[&id];
                diagnostics = h.diagnostics.clone();
                &h.draft.effective_options
            }
            StageRef::Compound(id) => &state.compounds[&id].effective_options,
            StageRef::Sorted(id) => {
                let s = &state.sorted[&id];
                diagnostics = s.diagnostics.clone();
                &s.effective_options
            }
            StageRef::Tagged(id) => {
                let t = &state.tagged[&id];
                diagnostics = state.sorted[&t.sorted].diagnostics.clone();
                &t.effective_options
            }
            _ => return Err(EngineError::handle()),
        };
        for kind in request.outputs {
            let mut w = hub::serialize::Writer::new(remaining);
            let (name, mime) = match (stage, kind) {
                (StageRef::Compound(id), ArtifactKind::CompoundXml) => {
                    hub::stages::compound(&state.compounds[&id], p, &mut w)?;
                    ("Document.xml", "application/xml")
                }
                (StageRef::Compound(id), ArtifactKind::Statistics) => {
                    hub::reports::statistics(
                        &state.compounds[&id],
                        p,
                        &request.source_context,
                        request.statistics_instant.as_deref(),
                        &mut w,
                    )?;
                    ("Statistics.xhtml", "application/xhtml+xml")
                }
                (StageRef::Sorted(id), k) => {
                    let s = &state.sorted[&id];
                    let preview = k == ArtifactKind::SortedPreview;
                    hub::stages::sorted(
                        &state.compounds[&s.workspace.compound],
                        s,
                        p,
                        &mut w,
                        preview,
                        &request.source_context,
                    )?;
                    if preview {
                        ("sorted.xhtml", "application/xhtml+xml")
                    } else {
                        ("DocumentStoriesSorted.xml", "application/xml")
                    }
                }
                (StageRef::Tagged(id), _) => {
                    let t = &state.tagged[&id];
                    let s = &state.sorted[&t.sorted];
                    hub::stages::tagged(&state.compounds[&s.workspace.compound], s, t, p, &mut w)?;
                    ("tagged.xml", "application/xml")
                }
                (StageRef::Hub(id), ArtifactKind::Media) => {
                    for a in &state.hubs[&id].draft.media.assets {
                        remaining = remaining
                            .checked_sub(a.bytes.len() as u64)
                            .ok_or_else(|| EngineError::limit("Media artifact set"))?;
                        result.push(a.clone());
                    }
                    continue;
                }
                (StageRef::Hub(id), k) => {
                    hub::stages::hub_out(
                        &state.hubs[&id],
                        k,
                        &request.source_context,
                        &p.metadata.limits,
                        &mut w,
                    )?;
                    match k {
                        ArtifactKind::HubXml => ("hub.xml", "application/xml"),
                        ArtifactKind::HubWithoutSrcpath => {
                            ("hub-without-srcpath.xml", "application/xml")
                        }
                        _ => ("hub.txt", "text/plain"),
                    }
                }
                _ => unreachable!("validated request"),
            };
            let bytes = w.finish();
            let already_checked = kind == ArtifactKind::HubXml
                && request.source_context.basename.is_none()
                && request.source_context.archive_dir_uri.is_none();
            if mime != "text/plain" && !already_checked {
                hub::serialize::check_xml(
                    &bytes,
                    &p.metadata.limits,
                    matches!(stage, StageRef::Hub(_)),
                )?;
            }
            remaining -= bytes.len() as u64;
            result.push(Artifact {
                kind,
                name: name.into(),
                media_type: mime.into(),
                bytes,
                source: None,
            });
        }
        let mut out = OperationOutput::new(ArtifactSet {
            artifacts: result,
            media_references: vec![],
            source_hash: p.metadata.source_hash.clone(),
            effective_options: options.clone(),
            diagnostics: diagnostics.clone(),
        });
        out.diagnostics = diagnostics;
        Ok(out)
    }
    pub fn resource_requirements(
        &self,
        stage: StageRef,
        operation: OperationSpec,
    ) -> EngineResult<Vec<ResourceNeed>> {
        match (stage, operation) {
            (StageRef::Mapped(id), OperationSpec::PreparePandoc { target }) => {
                match self.pandoc_draft(id, target, false) {
                    Ok(_) => Ok(OperationOutput::new(vec![])),
                    Err(EngineError::ResourceRequired(needs)) => Ok(OperationOutput::new(needs)),
                    Err(e) => Err(e),
                }
            }
            (StageRef::Preparation(id), OperationSpec::ToPandoc { supplements }) => {
                let state = self
                    .documents
                    .get(&stage.document())
                    .ok_or_else(EngineError::handle)?;
                let prepared = state
                    .preparations
                    .get(&id)
                    .ok_or_else(EngineError::handle)?;
                editorial::projection::require_derivatives(prepared)?;
                editorial::projection::validate_supplements(
                    &prepared.public,
                    &supplements,
                    state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes,
                )?;
                Ok(OperationOutput::new(vec![]))
            }
            (StageRef::Document(doc), OperationSpec::BuildEditorial { profile }) => {
                self.package(doc)?;
                profile.options()?;
                Ok(OperationOutput::new(vec![]))
            }
            (
                StageRef::Editorial(id),
                OperationSpec::ApplyMapping { profile }
                | OperationSpec::ApplyMappingWith {
                    request: MappingRequest { profile, .. },
                },
            ) => {
                self.editorial_document(id)?;
                profile.validate(
                    self.package(stage.document())?
                        .metadata
                        .limits
                        .max_artifact_bytes
                        .get(),
                )?;
                Ok(OperationOutput::new(vec![]))
            }
            (
                StageRef::Tagged(id),
                OperationSpec::ToHub { options } | OperationSpec::ProjectHubProperties { options },
            ) => match self.hub_draft(id, &options, true, &[]) {
                Err(EngineError::ResourceRequired(needs)) => Ok(OperationOutput::new(needs)),
                Err(err) => Err(err),
                Ok(_) => Ok(OperationOutput::new(vec![])),
            },
            (
                StageRef::Tagged(id),
                OperationSpec::ProjectHubPropertiesWithFontmaps { options, fontmaps },
            ) => match self.hub_draft(id, &options, true, &fontmaps) {
                Err(EngineError::ResourceRequired(needs)) => Ok(OperationOutput::new(needs)),
                Err(error) => Err(error),
                Ok(_) => Ok(OperationOutput::new(vec![])),
            },
            (StageRef::Hub(id), OperationSpec::ToDocBook { options }) => {
                let h = self.hub_document(id)?.value;
                docbook::validate(h, &options)?;
                Ok(OperationOutput::new(vec![]))
            }
            (StageRef::Hub(id), OperationSpec::Styles { request }) => {
                let h = self.hub_document(id)?.value;
                style_exports::validate(h, &request)?;
                Ok(OperationOutput::new(vec![]))
            }
            (StageRef::Compound(id), OperationSpec::Modify { request }) => {
                match self.modify_draft(id, &request) {
                    Err(EngineError::ResourceRequired(needs)) => Ok(OperationOutput::new(needs)),
                    Err(error) => Err(error),
                    Ok(_) => Ok(OperationOutput::new(vec![])),
                }
            }
            (_, OperationSpec::Artifacts { request }) => {
                self.documents
                    .get(&stage.document())
                    .ok_or_else(EngineError::handle)?
                    .validate_request(stage, &request)?;
                Ok(OperationOutput::new(vec![]))
            }
            _ => Err(EngineError::handle()),
        }
    }
    pub fn supply_resource(
        &mut self,
        document: DocumentId,
        supplied: SuppliedResource,
    ) -> EngineResult<()> {
        let state = self
            .documents
            .get_mut(&document)
            .ok_or_else(EngineError::handle)?;
        state
            .cache
            .supply(document, &state.package.metadata, supplied)?;
        Ok(OperationOutput::new(()))
    }
    pub fn evict_resources(
        &mut self,
        document: DocumentId,
        resource_ids: Vec<ResourceId>,
    ) -> EngineResult<()> {
        let state = self
            .documents
            .get_mut(&document)
            .ok_or_else(EngineError::handle)?;
        state.cache.evict(&state.package.metadata, &resource_ids)?;
        Ok(OperationOutput::new(()))
    }
    pub fn release(&mut self, document: DocumentId) -> EngineResult<()> {
        self.documents
            .remove(&document)
            .ok_or_else(EngineError::handle)?;
        Ok(OperationOutput::new(()))
    }
    pub fn release_stage(&mut self, stage: StageRef) -> EngineResult<()> {
        let state = self
            .documents
            .get_mut(&stage.document())
            .ok_or_else(EngineError::handle)?;
        let mut releases = state.stages.release(stage)?;
        // A caller may borrow the compound and build other stages on it. Keep those siblings live.
        let empty: Vec<_> = state
            .editorial_compounds
            .iter()
            .copied()
            .filter(|c| {
                state
                    .stages
                    .children
                    .get(&StageRef::Compound(*c))
                    .is_some_and(|children| children.is_empty())
            })
            .collect();
        for c in empty {
            releases.extend(state.stages.release(StageRef::Compound(c))?);
        }
        for released in releases {
            state.patched.remove(&released);
            if let Some(bytes) = state.editorial_charges.remove(&released) {
                state.editorial_bytes -= bytes;
            }
            match released {
                StageRef::Compound(id) => {
                    state.variants.remove(&id);
                    state.policies.remove(&id);
                    state.compounds.remove(&id);
                    state.editorial_compounds.remove(&id);
                }
                StageRef::Sorted(id) => {
                    state.sorted.remove(&id);
                }
                StageRef::Editorial(id) => {
                    state.editorial.remove(&id);
                }
                StageRef::Preparation(id) => {
                    state.preparations.remove(&id);
                }
                StageRef::Mapped(id) => {
                    state.mapped.remove(&id);
                }
                StageRef::Hub(id) => {
                    state.hubs.remove(&id);
                }
                StageRef::Tagged(id) => {
                    state.tagged.remove(&id);
                }
                _ => (),
            }
        }
        Ok(OperationOutput::new(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn releasing_a_stage_invalidates_only_its_descendants() {
        let mut graph = Stages::default();
        let session = 1.try_into().unwrap();
        let root = graph
            .insert(session, None, |h| StageRef::Document(DocumentId(h)))
            .unwrap();
        let compound = graph
            .insert(session, Some(root), |h| StageRef::Compound(CompoundId(h)))
            .unwrap();
        let sorted = graph
            .insert(session, Some(compound), |h| StageRef::Sorted(SortedId(h)))
            .unwrap();
        let sibling = graph
            .insert(session, Some(root), |h| StageRef::Editorial(EditorialId(h)))
            .unwrap();
        let wrong = StageRef::Hub(HubId(compound.handle()));
        assert_eq!(graph.release(wrong).unwrap_err().code(), "invalid_handle");
        assert_eq!(
            graph
                .insert(2.try_into().unwrap(), Some(compound), |h| StageRef::Sorted(
                    SortedId(h)
                ))
                .unwrap_err()
                .code(),
            "invalid_handle"
        );
        graph.release(compound).unwrap();
        assert_eq!(graph.release(sorted).unwrap_err().code(), "invalid_handle");
        assert_eq!(
            graph
                .insert(session, Some(compound), |h| StageRef::Sorted(SortedId(h)))
                .unwrap_err()
                .code(),
            "invalid_handle"
        );
        graph.release(sibling).unwrap();
        assert!(graph.children.contains_key(&root));
    }
}

#[cfg(test)]
#[path = "../tests/support/raw_hub.rs"]
mod raw_hub_compatibility;
