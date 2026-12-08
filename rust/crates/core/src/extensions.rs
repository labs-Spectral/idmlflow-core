//! Validated phase boundaries. Each successful adoption has its own typed handle.
use super::*;
use crate::compound::{included_part, node_base, resolve_path};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(super) fn invalid(message: &str) -> EngineError {
    EngineError::new("invalid_extension", "extensions", message)
}
pub(super) fn valid_text(s: &str) -> Result<(), EngineError> {
    if s.chars().all(::xml::common::is_xml10_char) {
        Ok(())
    } else {
        Err(invalid("Invalid XML character"))
    }
}

// XML Schema language lexical space. Tagged XML also permits the XML language reset.
fn language_tag(value: &str) -> bool {
    let mut parts = value.split('-');
    let primary = parts.next().unwrap_or_default();
    (1..=8).contains(&primary.len())
        && primary.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|s| (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn workspace_options(c: &CompoundDocument) -> CompatibilityOptions {
    // P007 only declares compound/export parameters. Its unfiltered workspace hook
    // uses native resolver defaults, independently of those package export options.
    if c.options.entrypoint == "P007" {
        CompatibilityOptions::default()
    } else {
        c.options.clone()
    }
}

pub(super) struct Fields {
    pub content: Vec<ContentField>,
    pub references: Vec<PartReference>,
    indexes: BTreeMap<SourceRef, usize>,
}
impl Fields {
    pub fn new(c: &CompoundDocument, p: &Package, limit: u64) -> Result<Self, EngineError> {
        let mut f = Self {
            content: vec![],
            references: vec![],
            indexes: BTreeMap::new(),
        };
        let mut left = limit;
        for part in &c.parts {
            let a = &p.xml[part];
            for (i, n) in a.nodes.iter().enumerate() {
                let text = match &n.kind {
                    XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value }
                        if n.parent.is_some_and(|i| {
                            a.nodes[i.get() as usize]
                                .element_name()
                                .is_some_and(|q| q.namespace.is_none() && q.local == "Content")
                        }) =>
                    {
                        Some(value.as_str())
                    }
                    _ => None,
                };
                let src = n
                    .element_name()
                    .filter(|q| included_part(q))
                    .and_then(|_| n.attribute(None, "src"));
                if let Some(value) = text.or(src) {
                    xml::charge(
                        &mut left,
                        (256 + 2 * part.len()
                            + 2 * n.attribute(None, "Self").map_or(0, str::len)
                            + value.len()) as u64,
                        "Phase source fields",
                    )?;
                    let source = n.source_ref(part);
                    if f.indexes.insert(source.clone(), i).is_some() {
                        return Err(invalid("Ambiguous editable source identity"));
                    }
                    if text.is_some() {
                        f.content.push(ContentField {
                            source,
                            text: value.into(),
                        })
                    } else {
                        f.references.push(PartReference {
                            source,
                            src: value.into(),
                        })
                    }
                }
            }
        }
        Ok(f)
    }
}

// Preserve pre-existing unresolved relationships. Geometry, fallback and presentation
// diagnostics remain available on the resolved stage without participating in this gate.
type BrokenReference = (SourceRef, String, String);
fn broken_references(
    id: CompoundId,
    c: &CompoundDocument,
    p: &Package,
    limit: u64,
) -> Result<BTreeMap<BrokenReference, usize>, EngineError> {
    let opts = workspace_options(c);
    let resolved = resolve::resolve_source(
        c,
        &resolve::ResolveOptions {
            package: p,
            compound_id: id,
            requested: &opts,
            policy: None,
        },
        limit,
    )?;
    let mut counts = BTreeMap::new();
    let mut record = |source: SourceRef, field: String, target: String| {
        *counts.entry((source, field, target)).or_default() += 1;
    };
    let mut stories = BTreeSet::new();
    for i in 0..c.nodes.len() {
        let (part, node) = c.source(p, i);
        if node
            .element_name()
            .is_some_and(|q| q.namespace.is_none() && q.local == "Story")
            && let Some(id) = node.attribute(None, "Self")
            && !stories.insert(id)
        {
            record(
                node.source_ref(part),
                "duplicate Story Self".into(),
                id.into(),
            );
        }
    }
    for frame in &resolved.frames {
        let (part, node) = c.source(p, frame.node.get() as usize);
        for (field, to) in [
            ("ParentStory", frame.story),
            ("PreviousTextFrame", frame.previous),
            ("NextTextFrame", frame.next),
            ("ItemLayer", frame.layer),
        ] {
            if to.is_none()
                && let Some(target) = node.attribute(None, field).filter(|s| *s != "n")
            {
                record(node.source_ref(part), field.into(), target.into());
            }
        }
    }
    for rel in &resolved.relations {
        if rel.target.is_none()
            && matches!(
                rel.kind,
                RelationKind::StoryRef
                    | RelationKind::FigureRef
                    | RelationKind::Endnote
                    | RelationKind::EndnoteRange
                    | RelationKind::XmlContent
            )
        {
            let (part, node) = c.source(p, rel.source.get() as usize);
            let target = rel
                .value
                .as_deref()
                .or_else(|| node.attribute(None, "EndnoteTextRange"))
                .or_else(|| node.attribute(None, "SourceEndnote"))
                .unwrap_or_default();
            record(
                node.source_ref(part),
                format!("{:?}", rel.kind),
                target.into(),
            );
        }
    }
    let graph = &resolved.reference_graph;
    for edge in &graph.edges {
        if let Some(reason) = resolve::references::edge_problem(graph, edge) {
            let (part, node) = c.source(p, edge.source.get() as usize);
            record(
                node.source_ref(part),
                format!("{:?}", edge.usage),
                reason.into(),
            );
        }
    }
    for (cross_reference, topic) in &graph.cyclic_see_links {
        let source = &graph.nodes[cross_reference].source;
        let destination = &graph.nodes[topic].source;
        record(
            source.clone(),
            "index_reference_cycle".into(),
            destination
                .native_id
                .clone()
                .expect("referenced Topic Self"),
        );
    }
    let inspected = styles::inspect(
        p,
        c,
        InspectOptions {
            compatibility: opts,
        },
        Some(limit),
    )?
    .value;
    for usage in inspected.style_usages {
        if usage.style.is_none() {
            record(usage.source, usage.property, usage.reference)
        }
    }
    for style in inspected.styles {
        if let Some(base) = style.based_on
            && base.resolved.is_none()
            && base.reference != style.key.native_id
        {
            let value_type = base.value_type.as_deref().unwrap_or("object");
            record(
                base.source,
                format!("BasedOn ({value_type})"),
                base.reference,
            );
        }
    }
    Ok(counts)
}
pub(super) fn apply_edits(
    id: CompoundId,
    p: &mut Package,
    c: &CompoundDocument,
    edits: Vec<CompoundEdit>,
    limit: u64,
) -> Result<CompoundDocument, EngineError> {
    let prior = edits
        .iter()
        .any(|e| matches!(e, CompoundEdit::SetPartReference { .. }))
        .then(|| broken_references(id, c, p, limit))
        .transpose()?;
    let fields = Fields::new(c, p, limit)?;
    let mut dirty = BTreeSet::new();
    let mut identical_copies = BTreeMap::new();
    for edit in edits {
        let source = match &edit {
            CompoundEdit::SetContent { source, .. }
            | CompoundEdit::SetPartReference { source, .. } => source,
        };
        let i = *fields
            .indexes
            .get(source)
            .ok_or_else(|| invalid("Unknown source reference"))?;
        let part = source.part.clone();
        let a = &p.xml[&part];
        match &edit {
            CompoundEdit::SetPartReference { src, .. } => {
                let q = a.nodes[i]
                    .element_name()
                    .filter(|q| included_part(q))
                    .ok_or_else(|| invalid("Expected a package inclusion"))?;
                let path = node_base(a, &part, i)
                    .and_then(|base| resolve_path(&base, src))
                    .ok_or_else(|| invalid("Invalid package reference"))?;
                // A byte-identical part copy carries the original source locations of
                // existing broken references even if the new package member has another name.
                if prior.as_ref().is_some_and(|baseline| !baseline.is_empty())
                    && let Some(original) = a.nodes[i].attribute(None, "src").and_then(|src| {
                        node_base(a, &part, i).and_then(|base| resolve_path(&base, src))
                    })
                    && original != path
                    && p.parts
                        .get(&path)
                        .zip(p.parts.get(&original))
                        .is_some_and(|(copy, prior)| copy == prior)
                {
                    // A colon cannot occur in a package path. All relocated copies of
                    // these bytes therefore share a distinct, order-independent key.
                    let key = identical_copies
                        .entry(original.clone())
                        .or_insert_with(|| {
                            format!("sha256:{:x}", Sha256::digest(&*p.parts[&original]))
                        })
                        .clone();
                    identical_copies.insert(path.clone(), key);
                }
                let target = p
                    .xml
                    .get(&path)
                    .and_then(|a| a.nodes.iter().find_map(XmlNode::element_name));
                if !target.is_some_and(|t| t.local == q.local && t.namespace == q.namespace) {
                    return Err(invalid("Missing or incompatible package reference"));
                }
            }
            CompoundEdit::SetContent { text, .. } => valid_text(text)?,
        }
        if !dirty.contains(&part) {
            editorial::size(a.as_ref(), limit)?;
        }
        let arena = Arc::make_mut(p.xml.get_mut(&part).unwrap());
        match (edit, &mut arena.nodes[i].kind) {
            (
                CompoundEdit::SetContent { text, .. },
                XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value },
            ) => *value = text,
            (
                CompoundEdit::SetPartReference { src, .. },
                XmlNodeKind::Element { attributes, .. },
            ) => {
                attributes
                    .iter_mut()
                    .find(|a| a.name.namespace.is_none() && a.name.local == "src")
                    .ok_or_else(|| invalid("Missing src"))?
                    .value = src;
            }
            _ => return Err(invalid("Operation incompatible with source node")),
        }
        dirty.insert(part);
    }
    for path in &dirty {
        let bytes = modify::part_xml(p, path, None)?;
        p.parts.insert(path.clone(), Arc::new(bytes));
    }
    modify::check_parts(p, &dirty)?;
    let candidate = CompoundDocument::assemble_with_limit(
        p,
        c.options.clone(),
        c.effective_options.clone(),
        Some(limit),
    )?;
    if let Some(prior) = prior {
        let canonical = |mut source: SourceRef| {
            if let Some(key) = identical_copies.get(&source.part) {
                source.part.clone_from(key);
            }
            source
        };
        let mut previous = BTreeMap::<_, usize>::new();
        for ((source, field, target), count) in prior {
            *previous
                .entry((canonical(source), field, target))
                .or_default() += count;
        }
        for ((source, field, target), count) in broken_references(id, &candidate, p, limit)? {
            let key = (canonical(source.clone()), field.clone(), target.clone());
            let available = previous.entry(key).or_default();
            if count > *available {
                let mut error = EngineError::new(
                    "broken_phase_reference",
                    "extensions",
                    format!("Invalid {field} target: {target}"),
                )
                .in_part(&source.part);
                error.set_locator(Some(source.locator));
                return Err(error);
            }
            *available -= count;
        }
    }
    Ok(candidate)
}

impl Engine {
    /// A fresh compound branch for a transaction on the caller's exact stage variant.
    /// Its source parts are shared with its parent and its owned indexes/model are charged.
    pub fn fork_compound(&mut self, compound: CompoundId) -> EngineResult<CompoundId> {
        let parent = StageRef::Compound(compound);
        let state = self
            .documents
            .get_mut(&parent.document())
            .ok_or_else(EngineError::handle)?;
        let model = state
            .compounds
            .get(&compound)
            .ok_or_else(EngineError::handle)?;
        let limit = state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        let mut charge = editorial::size(model, limit)?;
        let variant = state.variants.get(&compound);
        if let Some(package) = variant {
            charge += modify::index_charge(package, limit - charge)?;
        }
        let next = CompoundId(Handle {
            session: compound.0.session,
            slot: state
                .stages
                .next_slot
                .try_into()
                .map_err(|_| EngineError::limit("Stage identifiers"))?,
        });
        let policy = if let Some(source) = state.policies.get(&compound) {
            // Bound the decision array before allocating a copy, then charge its actual new IDs.
            editorial::size(&source.decisions, limit - charge)?;
            let policy = WorkspacePolicy {
                compound: next,
                generation: next.0.slot,
                decisions: source.decisions.clone(),
            };
            charge += editorial::size(&policy, limit - charge)?;
            Some(policy)
        } else {
            None
        };
        let model = model.clone();
        let variant = variant.cloned();
        let child = state.stages.insert(compound.0.session, Some(parent), |h| {
            StageRef::Compound(CompoundId(h))
        })?;
        debug_assert_eq!(child, StageRef::Compound(next));
        state.compounds.insert(next, model);
        if let Some(package) = variant {
            state.variants.insert(next, package);
        }
        if let Some(policy) = policy {
            state.policies.insert(next, policy);
        }
        state.editorial_charges.insert(child, charge);
        state.editorial_bytes += charge;
        Ok(OperationOutput::new(next))
    }

    pub fn phase_document(&self, stage: StageRef) -> EngineResult<PhaseDocument<'_>> {
        let state = self
            .documents
            .get(&stage.document())
            .ok_or_else(EngineError::handle)?;
        let data = match stage {
            StageRef::Compound(id) => {
                let c = self.compound_document(id)?.value;
                let f = Fields::new(
                    c,
                    state.compound_package(id),
                    state.package.metadata.limits.max_artifact_bytes.get(),
                )?;
                PhaseData::Compound {
                    document: c,
                    parts: c
                        .parts
                        .iter()
                        .map(|s| (s.as_str(), state.compound_package(id).xml[s].as_ref()))
                        .collect(),
                    content: f.content,
                    references: f.references,
                    before_workspace_filter: self
                        .before_workspace_filter(id, workspace_options(c))?
                        .value,
                }
            }
            StageRef::Sorted(id) => PhaseData::Sorted {
                document: self.resolved_source(id)?.value,
            },
            StageRef::Tagged(id) => PhaseData::Tagged {
                document: self.tagged_document(id)?.value,
            },
            StageRef::Hub(id) => PhaseData::Hub {
                xml: std::str::from_utf8(&self.hub_document(id)?.value.xml)
                    .map_err(|_| invalid("Invalid Hub encoding"))?,
            },
            StageRef::Editorial(id) => PhaseData::Editorial {
                document: self.editorial_document(id)?.value,
            },
            _ => return Err(invalid("Unsupported extension phase")),
        };
        let doc = PhaseDocument {
            schema_version: 1,
            stage,
            generation: stage.handle().slot,
            data,
        };
        editorial::size(&doc, state.package.metadata.limits.max_artifact_bytes.get())?;
        Ok(OperationOutput::new(doc))
    }
    pub fn apply_phase_patch(
        &mut self,
        stage: StageRef,
        patch: PhasePatch,
    ) -> EngineResult<StageRef> {
        let state = self
            .documents
            .get_mut(&stage.document())
            .ok_or_else(EngineError::handle)?;
        if !state.stages.children.contains_key(&stage) {
            return Err(EngineError::handle());
        }
        if patch.stage != stage
            || patch.generation != stage.handle().slot
            || state.patched.contains(&stage)
        {
            return Err(EngineError::new(
                "stale_generation",
                "extensions",
                "The patch does not target the current phase generation",
            ));
        }
        if patch.schema_version != 1 {
            return Err(invalid("Unknown patch schema version"));
        }
        let limit = state.package.metadata.limits.max_artifact_bytes.get() - state.editorial_bytes;
        editorial::size(&patch, limit)?;
        let session = stage.handle().session;
        let next = Handle {
            session,
            slot: state
                .stages
                .next_slot
                .try_into()
                .map_err(|_| EngineError::limit("Stage identifiers"))?,
        };
        let (child, charge) = match (stage, patch.patch) {
            (StageRef::Compound(id), PhaseChanges::Compound { edits, workspace }) => {
                let parent = state.compound_package(id);
                let index_bytes = modify::index_charge(parent, limit)?;
                let mut variant = parent.clone();
                let c = apply_edits(id, &mut variant, &state.compounds[&id], edits, limit)?;
                let decisions = workspace.unwrap_or_else(|| {
                    state
                        .policies
                        .get(&id)
                        .map(|p| p.decisions.clone())
                        .unwrap_or_default()
                });
                let new = CompoundId(next);
                let policy = WorkspacePolicy {
                    compound: new,
                    generation: next.slot,
                    decisions,
                };
                resolve::before_filter(
                    &c,
                    &resolve::ResolveOptions {
                        package: &variant,
                        compound_id: new,
                        requested: &workspace_options(&c),
                        policy: Some(&policy),
                    },
                )?;
                let mut bytes = index_bytes + editorial::size(&c, limit - index_bytes)?;
                bytes += editorial::size(&policy, limit - bytes)?;
                for (name, data) in &variant.parts {
                    if !Arc::ptr_eq(data, &parent.parts[name]) {
                        bytes += editorial::size(&*variant.xml[name], limit - bytes)?;
                        bytes = bytes
                            .checked_add(data.len() as u64)
                            .filter(|&n| n <= limit)
                            .ok_or_else(|| EngineError::limit("Patched XML parts"))?;
                    }
                }
                let child = state
                    .stages
                    .insert(session, Some(stage), |h| StageRef::Compound(CompoundId(h)))?;
                state.compounds.insert(new, c);
                state.variants.insert(new, variant);
                state.policies.insert(new, policy);
                (child, bytes)
            }
            (StageRef::Sorted(id), PhaseChanges::Sorted { options, workspace }) => {
                let c = state.sorted[&id].workspace.compound;
                let policy = WorkspacePolicy {
                    compound: c,
                    generation: c.0.slot,
                    decisions: workspace,
                };
                let sorted = resolve::resolve_source(
                    &state.compounds[&c],
                    &resolve::ResolveOptions {
                        package: state.compound_package(c),
                        compound_id: c,
                        requested: &options,
                        policy: Some(&policy),
                    },
                    limit,
                )?;
                let bytes = editorial::size(&sorted, limit)?;
                let child = state
                    .stages
                    .insert(session, Some(stage), |h| StageRef::Sorted(SortedId(h)))?;
                state.sorted.insert(SortedId(next), sorted);
                (child, bytes)
            }
            (StageRef::Tagged(id), PhaseChanges::Tagged { attributes }) => {
                editorial::size(&state.tagged[&id], limit)?;
                let mut t = state.tagged[&id].clone();
                for edit in attributes {
                    valid_text(&edit.value)?;
                    let node = t
                        .nodes
                        .get_mut(
                            usize::try_from(edit.node.get())
                                .map_err(|_| invalid("Unknown tagged element"))?,
                        )
                        .filter(|n| n.name.is_some())
                        .ok_or_else(|| invalid("Unknown tagged element"))?;
                    let key = match edit.attribute {
                        TaggedAttribute::Lang => {
                            if !edit.value.is_empty() && !language_tag(&edit.value) {
                                return Err(invalid("Invalid tagged language"));
                            }
                            "{http://www.w3.org/XML/1998/namespace}lang"
                        }
                        TaggedAttribute::Role => "role",
                    };
                    node.attributes.insert(key.into(), edit.value);
                }
                let bytes = editorial::size(&t, limit)?;
                let child = state
                    .stages
                    .insert(session, Some(stage), |h| StageRef::Tagged(TaggedId(h)))?;
                state.tagged.insert(TaggedId(next), t);
                (child, bytes)
            }
            (StageRef::Hub(id), PhaseChanges::Hub { language }) => {
                let h = &state.hubs[&id];
                if h.draft.effective_options.values["hub-version"] == "1.0"
                    || !language_tag(&language)
                {
                    return Err(invalid(
                        "Invalid Hub language or unsupported legacy Hub root",
                    ));
                }
                editorial::size(&h.draft, limit)?;
                let mut draft = h.draft.clone();
                draft.language = Some(language);
                let tagged = &state.tagged[&draft.tagged];
                let sorted = &state.sorted[&tagged.sorted];
                let c = sorted.workspace.compound;
                let output = OperationOutput {
                    value: draft,
                    versions: Versions::default(),
                    diagnostics: h.diagnostics[..h.draft_diagnostics].to_vec(),
                };
                let h = hub::cleanup::finalize(
                    output,
                    tagged,
                    sorted,
                    &state.compounds[&c],
                    state.compound_package(c),
                )?;
                let bytes = editorial::size(&h, limit)?;
                let child = state
                    .stages
                    .insert(session, Some(stage), |h| StageRef::Hub(HubId(h)))?;
                state.hubs.insert(HubId(next), h);
                (child, bytes)
            }
            (StageRef::Editorial(id), PhaseChanges::Editorial { paragraph_styles }) => {
                editorial::size(&state.editorial[&id], limit)?;
                let mut e = state.editorial[&id].clone();
                let styles: BTreeSet<_> = e.styles.iter().map(|s| &s.key).collect();
                let mut placements: BTreeMap<_, _> = e
                    .paragraphs
                    .iter_mut()
                    .map(|p| ((p.placement, p.source.clone()), p))
                    .collect();
                for change in paragraph_styles {
                    let p = placements
                        .get_mut(&(change.placement, change.source))
                        .ok_or_else(|| invalid("Unknown editorial paragraph placement"))?;
                    if change.style.as_ref().is_some_and(|k| {
                        k.category != StyleCategory::Paragraph || !styles.contains(k)
                    }) {
                        return Err(invalid("Unknown native paragraph style"));
                    }
                    p.style = change.style;
                }
                e.used_styles = e
                    .paragraphs
                    .iter()
                    .flat_map(|p| {
                        p.style.iter().chain(
                            p.runs
                                .iter()
                                .filter(|r| !r.text.is_empty())
                                .flat_map(|r| r.styles.iter()),
                        )
                    })
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let bytes = editorial::size(&e, limit)?;
                let child = state.stages.insert(session, Some(stage), |h| {
                    StageRef::Editorial(EditorialId(h))
                })?;
                state.editorial.insert(EditorialId(next), e);
                (child, bytes)
            }
            _ => return Err(invalid("Patch body does not match the stage")),
        };
        state.editorial_bytes += charge;
        state.editorial_charges.insert(child, charge);
        state.patched.insert(stage);
        Ok(OperationOutput::new(child))
    }
}

impl WorkspaceBoundary {
    /// Compile explicit decisions in first-occurrence order. None abstains. Distinct
    /// explicit answers for the same physical object cannot form a source-keyed policy.
    pub fn policy_with(
        &self,
        mut predicate: impl FnMut(&WorkspaceObject) -> Option<bool>,
    ) -> Result<WorkspacePolicy, EngineError> {
        use std::collections::btree_map::Entry;
        let mut seen = BTreeMap::new();
        let mut decisions = vec![];
        for object in &self.objects {
            let Some(on_workspace) = predicate(object) else {
                continue;
            };
            match seen.entry(&object.source) {
                Entry::Vacant(slot) => {
                    slot.insert(on_workspace);
                    decisions.push(WorkspaceDecision {
                        source: object.source.clone(),
                        on_workspace,
                    });
                }
                Entry::Occupied(slot) if *slot.get() != on_workspace => {
                    let mut err = EngineError::new(
                        "conflicting_workspace_decision",
                        "extensions",
                        "Contradictory decisions for one physical workspace object",
                    )
                    .in_part(&object.source.part);
                    err.set_locator(Some(object.source.locator));
                    return Err(err);
                }
                Entry::Occupied(_) => (),
            }
        }
        Ok(WorkspacePolicy {
            compound: self.compound,
            generation: self.generation,
            decisions,
        })
    }
}
