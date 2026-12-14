use super::*;
use sha2::{Digest, Sha256};
mod capabilities;
mod derivatives;
mod equations;
mod media;
mod psd;
mod render;
mod source;
mod tiff;
use source::Source;
#[derive(serde::Serialize)]
pub(crate) struct Prepared {
    pub public: ProjectionPreparation,
    pub lists: ListAnalysis,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    image_bindings: Vec<(usize, usize)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub image_derivatives: Vec<Option<ImageDerivative>>,
}
pub(super) fn spend(left: &mut u64, n: usize) -> Result<()> {
    crate::xml::charge(left, n as u64, "Pandoc projection construction")
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hash_model(input: &impl serde::Serialize) -> Result<String> {
    struct Hash(Sha256);
    impl std::io::Write for Hash {
        fn write(&mut self, s: &[u8]) -> std::io::Result<usize> {
            self.0.update(s);
            Ok(s.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut h = Hash(Sha256::new());
    serde_json::to_writer(&mut h, input).map_err(|_| invalid("Unhashable projection input"))?;
    Ok(format!("{:x}", h.0.finalize()))
}
pub(crate) fn prepare(
    id: PreparationId,
    mapped: MappedId,
    m: &MappedDocument,
    e: &EditorialDocument,
    c: &CompoundDocument,
    p: &Package,
    cache: &crate::resources::Cache,
    target: ProjectionTarget,
    include_image_data: bool,
    mut left: u64,
) -> Result<(Prepared, Vec<Diagnostic>)> {
    if target.profile_version != 1 {
        return Err(invalid("Unknown projection target version"));
    }
    if !target.standalone && !target.metadata.is_empty() {
        return Err(invalid("Typed metadata requires a standalone target"));
    }
    spend(&mut left, target.raw_contracts.len().saturating_mul(64))?;
    let mut contracts = BTreeSet::new();
    for c in &target.raw_contracts {
        if c.format.trim().is_empty()
            || c.adapter_version.trim().is_empty()
            || !contracts.insert((&c.format, &c.adapter_version))
        {
            return Err(invalid(
                "Raw adapter contracts need a unique format/version pair",
            ));
        }
    }
    spend(&mut left, target.metadata.len().saturating_mul(32))?;
    let mut stack = target.metadata.values().map(|v| (v, 1)).collect::<Vec<_>>();
    while let Some((v, depth)) = stack.pop() {
        if depth > 64 {
            return Err(invalid("Excessive typed metadata nesting"));
        }
        match v {
            ProjectionMetadata::MetaMap(o) => {
                spend(&mut left, o.len().saturating_mul(32))?;
                stack.extend(o.values().map(|v| (v, depth + 1)));
            }
            ProjectionMetadata::MetaList(a) => {
                spend(&mut left, a.len().saturating_mul(32))?;
                stack.extend(a.iter().map(|v| (v, depth + 1)));
            }
            _ => {}
        }
    }
    left -= size(&target, left)?;
    let lists = analyze(mapped, m, e, c, p, &target.omit_numbers, left)?;
    lists.validate()?;
    left -= size(&lists, left)?;
    let s = Source::new(c, p, e, &mut left)?;
    let mut math_requests = equations::requests(&s, m, e, &mut left)?;
    let (resources, images) = media::resources(
        &s,
        m,
        e,
        cache,
        &target,
        include_image_data,
        &mut math_requests,
        &mut left,
    )?;
    let image_derivatives = vec![None; images.requests.len()];
    let model = (
        &e.resolved.source_hash,
        &e.profile,
        &e.paragraphs,
        &e.media,
        &p.metadata.manifest,
        &m.paragraphs,
        &m.math_field_rules,
        &m.selected_placements,
    );
    let model_hash = match m.reference_policy {
        Some(policy) => hash_model(&(model, policy))?,
        None => hash_model(&model)?,
    };
    Ok((
        Prepared {
            public: ProjectionPreparation {
                id,
                generation: id.0.slot,
                model_hash,
                profile_hash: hash_model(&(&m.profile, &target))?,
                target,
                resources,
                math_requests,
                image_requests: images.requests,
            },
            lists,
            image_bindings: images.bindings,
            image_derivatives,
        },
        images.diagnostics,
    ))
}
pub(crate) use derivatives::{
    ImageDerivative, require_derivatives, validate_derivative, validate_image_refusal,
};
pub(crate) fn validate_supplements(
    s: &ProjectionPreparation,
    x: &[MathSupplement],
    mut left: u64,
) -> Result<()> {
    left -= size(&x, left)?;
    equations::validate(s, x, &mut left).map(|_| ())
}
fn index_placements(
    source: &Source,
    m: &MappedDocument,
    left: &mut u64,
) -> Result<Vec<ProjectionIndexPlacement>> {
    let graph = &source.resolved.reference_graph;
    let edges = graph
        .edges
        .iter()
        .filter(|edge| edge.usage == ReferenceUse::IndexPlacement);
    let count = edges.clone().count();
    if count == 0 {
        return Ok(vec![]);
    }
    spend(
        left,
        count.saturating_add(graph.topics.len()).saturating_mul(64),
    )?;
    let edges: BTreeMap<_, _> = edges.map(|edge| (edge.source, edge)).collect();
    let topics: BTreeMap<_, _> = graph.topics.iter().map(|t| (t.node, t)).collect();
    let mut markers = vec![];
    for &placement in &m.selected_placements {
        let node = source.node(placement);
        let Some(edge) = edges.get(&node) else {
            continue;
        };
        let origin = &graph.nodes[&node];
        let ReferenceTarget::Internal { node: topic_node } = edge.target else {
            return Err(at(
                "unresolved_pandoc_index",
                "Selected index marker has no resolved topic",
                &origin.source,
            ));
        };
        let topic = topics.get(&topic_node).ok_or_else(|| {
            at(
                "unresolved_pandoc_index",
                "Selected index target is not a native topic",
                &origin.source,
            )
        })?;
        let destination = &graph.nodes[&topic_node];
        for src in [&origin.source, &destination.source] {
            reserve_source(left, &src.part, src.native_id.as_deref())?;
        }
        spend(
            left,
            320 + origin.identity.len() + destination.identity.len() + topic.name.len(),
        )?;
        markers.push(ProjectionIndexPlacement {
            placement,
            source_node: node,
            source: origin.source.clone(),
            source_identity: origin.identity.clone(),
            relationship: edge.usage,
            topic_node,
            topic: destination.source.clone(),
            topic_identity: destination.identity.clone(),
            topic_name: topic.name.clone(),
        });
    }
    Ok(markers)
}
pub(crate) fn finalize(
    s: &Prepared,
    m: &MappedDocument,
    e: &EditorialDocument,
    c: &CompoundDocument,
    p: &Package,
    supplements: Vec<MathSupplement>,
    limit: u64,
) -> EngineResult<PandocProjection> {
    let mut left = limit;
    require_derivatives(s)?;
    left -= size(&supplements, left)?;
    let order = equations::validate(&s.public, &supplements, &mut left)?;
    let source = Source::new(c, p, e, &mut left)?;
    for n in [
        size(&s.lists, left)?,
        size(&s.public.resources, left)?,
        size(&s.public.target, left)?,
        size(&m.events, left)?,
        size(&e.events, left)?,
    ] {
        crate::xml::charge(&mut left, n, "Projection receipt")?;
    }
    spend(&mut left, m.math_field_rules.len().saturating_mul(64))?;
    let index_placements = index_placements(&source, m, &mut left)?;
    let mut resources = s.public.resources.clone();
    derivatives::overlay(s, p, &mut resources, &mut left)?;
    let mut renderer =
        render::Renderer::new(source, m, e, s, &resources, &supplements, order, left)?;
    let ast = renderer.document()?;
    let mut diagnostics = std::mem::take(&mut renderer.diagnostics);
    let mut left = renderer.leftover();
    derivatives::refusal_diagnostics(s, &mut diagnostics, &mut left)?;
    let paragraphs = m
        .paragraphs
        .iter()
        .map(|mp| {
            let p = &e.paragraphs[idx(mp.paragraph)];
            let runs = mp
                .runs
                .iter()
                .map(|mr| {
                    let r = &p.runs[idx(mr.run)];
                    spend(
                        &mut left,
                        160 + r.source.part.len()
                            + r.source.native_id.as_ref().map_or(0, String::len)
                            + mr.rules.len() * 8,
                    )?;
                    Ok(ProjectionRunOrigin {
                        source: r.source.clone(),
                        placement: r.placement,
                        kind: r.kind,
                        range: r.range,
                        mapping_rules: mr.rules.clone(),
                    })
                })
                .collect::<Result<_>>()?;
            spend(
                &mut left,
                160 + p.source.part.len()
                    + p.source.native_id.as_ref().map_or(0, String::len)
                    + (p.constituents.len() + mp.math_fields.len()) * 8,
            )?;
            Ok(ProjectionParagraphOrigin {
                runs,
                math_fields: mp.math_fields.clone(),
                paragraph: mp.paragraph,
                source: p.source.clone(),
                placement: p.placement,
                constituents: p.constituents.clone(),
                source_break: p.source_break,
                note: renderer.note(p),
            })
        })
        .collect::<Result<_>>()?;
    let capabilities =
        capabilities::collect(&ast, &resources, m, e, index_placements.len(), &mut left)?;
    let out = PandocProjection {
        ast,
        resources,
        capabilities,
        receipt: ProjectionReceipt {
            preparation: s.public.id,
            source_hash: e.resolved.source_hash.clone(),
            model_hash: s.public.model_hash.clone(),
            profile_hash: s.public.profile_hash.clone(),
            list_analysis: s.lists.clone(),
            math_field_rules: m.math_field_rules.clone(),
            index_placements,
            events: e.events.iter().chain(&m.events).cloned().collect(),
            paragraphs,
            math: supplements,
            target: s.public.target.clone(),
        },
    };
    size(&out, limit)?;
    let mut output = OperationOutput::new(out);
    output.diagnostics = diagnostics;
    Ok(output)
}
