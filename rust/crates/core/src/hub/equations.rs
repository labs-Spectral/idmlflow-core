//! The P001 preparation and P005/P006 equation selections on the live Hub projection.
use super::*;
use crate::math;
fn mathematical(s: &Source, i: usize) -> bool {
    s.xml[i].element_name().is_some_and(|q| {
        q.namespace.as_deref() == Some("http://www.w3.org/1998/Math/MathML") && q.local == "math"
    })
}
fn append(
    out: EngineResult<MathMlResult>,
    kind: MathSourceKind,
    tag: SafeInteger,
    source_node: SafeInteger,
    source: &SourceRef,
    diagnostics: &mut Vec<Diagnostic>,
    b: &mut Budget,
    equations: &mut Vec<HubEquation>,
) -> Result<bool> {
    match out {
        Ok(mut out) => {
            b.charge(
                192 + out
                    .diagnostics
                    .iter()
                    .map(|d| 128 + d.message.len() + d.part.as_deref().map_or(0, str::len))
                    .sum::<usize>()
                    + out.value.mathml.len()
                    + out
                        .value
                        .snapshots
                        .iter()
                        .map(|s| s.xml.len() + 32)
                        .sum::<usize>(),
            )?;
            diagnostics.append(&mut out.diagnostics);
            equations.push(HubEquation {
                tagged_node: tag,
                source_node,
                source_kind: kind,
                field: None,
                result: out.value,
                media_placement: None,
            });
            Ok(true)
        }
        Err(e) if e.code() == "limit_exceeded" => Err(e),
        Err(e) => {
            let mut e = e.in_part(&source.part);
            e.set_locator(Some(source.locator));
            if let EngineError::Diagnostic(d) = e {
                b.charge(192 + d.message.len())?;
                diagnostics.push(*d);
            }
            Ok(false)
        }
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn project(
    s: &Source,
    compound: &CompoundDocument,
    tagged: &TaggedDocument,
    sorted: &ResolvedSource,
    media: &HubMedia,
    opts: &EffectiveOptions,
    pkg: &Package,
    fontmaps: &[FontMap],
    diagnostics: &mut Vec<Diagnostic>,
    b: &mut Budget,
) -> Result<(Vec<HubEquation>, Vec<SafeInteger>)> {
    let mut equations = vec![];
    let mut omitted = BTreeSet::new();
    let active = opts
        .values
        .get("mathtype2mml")
        .and_then(|v| v.as_str())
        .unwrap_or(if opts.entrypoint == "P009" {
            "yes+wmf"
        } else {
            "no"
        });
    let prep = opts
        .values
        .get("build-MathML-from-MathTools")
        .and_then(|v| v.as_bool())
        .unwrap_or(opts.entrypoint == "P009");
    let debug = opts.values.get("debug").is_some_and(|v| *v == true);
    let mut converted_media = BTreeMap::new();
    if active != "no" {
        for (placement, p) in media.placements.iter().enumerate() {
            if !p.embedded
                || !p
                    .fileref
                    .get(p.fileref.len().saturating_sub(4)..)
                    .is_some_and(|s| s.eq_ignore_ascii_case(".wmf"))
            {
                continue;
            }
            let origin = match &p.resource.origin {
                Some(MediaOrigin::Embedded(id)) => media.embedded.get(id.get() as usize),
                _ => None,
            };
            let src = &p.source;
            let mut l = pkg.metadata.limits.clone();
            l.max_artifact_bytes = l.max_artifact_bytes.min(b.0.try_into().unwrap());
            let out = if !active.contains("wmf") {
                Err(EngineError::new(
                    "formula_error",
                    "math",
                    "WMF conversion is inactive for the selected equation source",
                ))
            } else if matches!(
                p.resource.placeholder,
                Some(
                    MediaPlaceholder::Ambiguous
                        | MediaPlaceholder::ExtractionDisabled
                        | MediaPlaceholder::Budget
                )
            ) {
                Err(EngineError::new(
                    "formula_error",
                    "math",
                    "Selected embedded WMF is unavailable",
                ))
            } else if let Some(asset) = origin
                .and_then(|e| e.asset)
                .and_then(|id| media.assets.get(id.get() as usize))
            {
                b.charge(asset.bytes.len())?;
                math::convert_equation(
                    EquationInput {
                        source: src.clone(),
                        content: EquationContent::EmbeddedWmf(asset.bytes.clone()),
                        limits: l,
                    },
                    fontmaps,
                    MathOptions {
                        debug,
                        snapshots: if debug {
                            MathStage::ALL.to_vec()
                        } else {
                            vec![]
                        },
                        ..Default::default()
                    },
                )
            } else {
                Err(EngineError::new(
                    "formula_error",
                    "math",
                    "Missing selected embedded WMF bytes",
                ))
            };
            if append(
                out,
                MathSourceKind::EmbeddedWmf,
                p.tagged_node,
                p.source_node,
                src,
                diagnostics,
                b,
                &mut equations,
            )? {
                let equation = equations.last_mut().unwrap();
                equation.media_placement = Some(safe(placement));
                let xml = &mut equation.result.mathml;
                let pi = "<?tr M2M_211 MathML equation source:wmf?>";
                b.charge(pi.len() + 12)?;
                let i = xml.find('>').expect("serialized math root");
                if xml.as_bytes()[i - 1] == b'/' {
                    xml.replace_range(i - 1.., &format!(">{pi}</mml:math>"))
                } else {
                    xml.insert_str(i + 1, pi);
                }
                if p.resource.placeholder == Some(MediaPlaceholder::NonEmbeddable) {
                    *converted_media
                        .entry(src.part.as_str())
                        .or_insert_with(BTreeMap::new)
                        .entry(src.locator)
                        .or_insert(0usize) += 1;
                }
            }
        }
    }
    diagnostics.retain(|d| {
        if d.code == "media_nonembeddable"
            && let Some(key) = d.part.as_deref().zip(d.locator)
            && let Some(n) = converted_media
                .get_mut(key.0)
                .and_then(|entries| entries.get_mut(&key.1))
            && *n > 0
        {
            *n -= 1;
            false
        } else {
            true
        }
    });
    if sorted.math_tools_fields.is_empty()
        && !s
            .xml
            .iter()
            .any(|n| n.attribute(None, "MTMathZone").is_some())
    {
        return Ok((equations, vec![]));
    }
    let n = sorted.ordered_nodes.len();
    let tag_count = tagged.nodes.len();
    b.charge(
        n.saturating_mul(2)
            .saturating_add(tag_count.saturating_mul(8)),
    )?;
    let mut tag_ends: Vec<_> = (1..=tag_count).collect();
    for (i, node) in tagged.nodes.iter().enumerate().rev() {
        if let Some(parent) = node.parent {
            let parent = parent.get() as usize;
            tag_ends[parent] = tag_ends[parent].max(tag_ends[i]);
        }
    }
    let mut has_field_math = vec![false; n];
    let mut empty_field = vec![false; n];
    for placed in &tagged.math_tools_fields {
        let field = &sorted.math_tools_fields[placed.field.get() as usize];
        let owner = field.owner_placement.get() as usize;
        let position = field.field_placement.get() as usize;
        let kind = field.kind;
        let id = sorted.ordered_nodes[owner].node;
        let field_id = sorted.ordered_nodes[position].node;
        let wrapper = field_id.get() as usize;
        let (part, x) = compound.source(pkg, id.get() as usize);
        b.charge(128 + 2 * (part.len() + x.attribute(None, "Self").map_or(0, str::len)))?;
        let src = x.source_ref(part);
        let (part, field) = compound.source(pkg, wrapper);
        b.charge(128 + part.len() + field.attribute(None, "Self").map_or(0, str::len))?;
        let field_source = field.source_ref(part);
        let mut l = pkg.metadata.limits.clone();
        l.max_artifact_bytes = l.max_artifact_bytes.min(b.0.try_into().unwrap());
        let out = if prep {
            let value = if kind == MathSourceKind::MathToolsAttribute {
                let v = s.attr(wrapper, "MathToolsML").unwrap();
                b.charge(v.len())?;
                v.into()
            } else {
                s.text(wrapper, b)?
            };
            if !value.contains('<') {
                empty_field[owner] |= value.is_empty();
                continue;
            }
            math::convert_equation(
                EquationInput {
                    source: src.clone(),
                    content: EquationContent::MathTools(value),
                    limits: l,
                },
                &[],
                Default::default(),
            )
        } else if kind != MathSourceKind::MathToolsAttribute {
            let roots = s.children[wrapper]
                .iter()
                .copied()
                .filter(|&i| mathematical(s, i))
                .collect::<Vec<_>>();
            if roots.is_empty() {
                continue;
            }
            let mut ns = BTreeMap::new();
            let mut p = Some(wrapper);
            while let Some(i) = p {
                for binding in &s.xml[i].namespace_declarations {
                    b.charge(binding.prefix.len() + binding.uri.len() + 32)?;
                    ns.entry(binding.prefix.clone())
                        .or_insert_with(|| binding.uri.clone());
                }
                p = compound.nodes[i].parent.map(|v| v.get() as usize);
            }
            math::native_mathtools(&s.xml, &s.children, &roots, &ns, &l, &src)
        } else {
            continue;
        };
        let success = append(
            out,
            kind,
            placed.attachment.parent,
            id,
            &field_source,
            diagnostics,
            b,
            &mut equations,
        )?;
        if success {
            has_field_math[owner] = true;
            equations.last_mut().unwrap().field = Some(HubMathField {
                resolved_field: placed.field,
                source_node: field_id,
                source: field_source,
                attachment: placed.attachment,
            });
        }
    }
    if prep {
        let omit = prepared_omissions(s, sorted, has_field_math, &empty_field, b)?;
        for (i, node) in tagged.nodes.iter().enumerate() {
            if node.placement.is_some_and(|p| omit[p.get() as usize]) {
                omitted.insert(safe(i));
            }
        }
    }
    equations.sort_by_key(|e| match &e.field {
        Some(field) => (
            field
                .attachment
                .before
                .map_or(tag_ends[field.attachment.parent.get() as usize], |v| {
                    v.get() as usize
                }),
            0,
        ),
        None => (e.tagged_node.get() as usize, 1),
    });
    Ok((equations, omitted.into_iter().collect()))
}

/// P001 deletion after field unescaping, also used by sorted and tagged expert artifacts.
pub(super) fn prepared_omissions(
    s: &Source,
    sorted: &ResolvedSource,
    has_field_math: Vec<bool>,
    empty_field: &[bool],
    b: &mut Budget,
) -> Result<Vec<bool>> {
    let n = sorted.ordered_nodes.len();
    // idml2hub.xpl removes a zone only after unescaping its MathTools field.
    // An empty direct field explicitly retains the zone.
    b.charge(n.saturating_mul(4))?;
    let mut inside_wrapper = vec![false; n];
    for (i, r) in sorted.ordered_nodes.iter().enumerate() {
        inside_wrapper[i] = r.parent.is_some_and(|p| inside_wrapper[p.get() as usize])
            || s.name(r.node.get() as usize) == "MathToolsML";
    }
    let mut has_math = vec![false; n];
    let mut has_rectangle = vec![false; n];
    for (i, r) in sorted.ordered_nodes.iter().enumerate().rev() {
        let id = r.node.get() as usize;
        has_math[i] |= has_field_math[i] || (!inside_wrapper[i] && mathematical(s, id));
        has_rectangle[i] |= s.name(id) == "Rectangle";
        if let Some(p) = r.parent {
            let j = p.get() as usize;
            has_math[j] |= has_math[i];
            has_rectangle[j] |= has_rectangle[i];
        }
    }
    let mut omit = vec![false; n];
    for (i, r) in sorted.ordered_nodes.iter().enumerate() {
        let id = r.node.get() as usize;
        if r.parent.is_some_and(|p| omit[p.get() as usize]) {
            omit[i] = true;
            continue;
        }
        if s.attr(id, "MTMathZone").is_some() && !has_math[i] && !has_rectangle[i] {
            omit[i] = !empty_field[i];
        }
        if s.name(id) == "Content"
            && let Some(p) = r.parent
        {
            let j = p.get() as usize;
            if s.name(sorted.ordered_nodes[j].node.get() as usize) == "CharacterStyleRange"
                && has_math[j]
            {
                omit[i] = s
                    .text(id, b)?
                    .trim_matches([' ', '\n', '\r', '\t'])
                    .is_empty();
            }
        }
    }
    Ok(omit)
}
