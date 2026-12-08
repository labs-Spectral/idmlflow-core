//! Materialize each selected mathematical field once, at its own native placement.
use super::*;
use crate::xml::XmlBudget;
const MML: &str = "http://www.w3.org/1998/Math/MathML";
pub(super) fn requests(
    s: &Source,
    m: &MappedDocument,
    e: &EditorialDocument,
    left: &mut u64,
) -> Result<Vec<MathRequest>> {
    spend(
        left,
        e.paragraphs
            .iter()
            .map(|p| p.math_fields.len())
            .sum::<usize>()
            .saturating_mul(96),
    )?;
    let known: BTreeSet<_> = e
        .paragraphs
        .iter()
        .flat_map(|p| p.math_fields.iter().copied())
        .collect();
    let kept: BTreeSet<_> = m
        .paragraphs
        .iter()
        .flat_map(|p| p.math_fields.iter().copied())
        .collect();
    let mut out = vec![];
    for (i, f) in e.resolved.math_tools_fields.iter().enumerate() {
        if m.selected_placements
            .binary_search(&f.field_placement)
            .is_err()
            || known.contains(&safe(i)) && !kept.contains(&safe(i))
        {
            continue;
        }
        let node = s.node(f.field_placement);
        let source = s.native.source(node, left)?;
        let bad = || {
            at(
                "invalid_math_field",
                "Expected one MathML math root with a qualified display mode",
                &source,
            )
        };
        let mathml = if f.kind == MathSourceKind::MathToolsAttribute {
            let v = s.native.attr(node, "MathToolsML").ok_or_else(bad)?;
            spend(left, v.len().saturating_mul(3))?;
            crate::math::remove_mathtools_declaration(v)
        } else {
            let mut elements = s.children[idx(node)]
                .iter()
                .copied()
                .filter(|&i| s.native.node(i).element_name().is_some());
            if let Some(root) = elements.next() {
                if elements.next().is_some()
                    || s.children[idx(node)]
                        .iter()
                        .any(|&n| s.native.data(n).is_some_and(|t| !t.trim().is_empty()))
                {
                    return Err(bad());
                }
                s.xml(root, left)?
            } else {
                let v = s.text(node, left)?;
                spend(left, v.len().saturating_mul(3))?;
                crate::math::remove_mathtools_declaration(&v)
            }
        };
        let limits = &s.native.package.metadata.limits;
        let mut budget = XmlBudget {
            nodes_left: limits.max_xml_nodes.get().min(*left / 64),
            text_left: limits.max_xml_text_bytes.get().min(*left),
        };
        let arena = XmlArena::parse(mathml.as_bytes(), limits, &mut budget).map_err(|err| {
            if err.code() == "limit_exceeded" {
                err
            } else {
                bad()
            }
        })?;
        let root = arena
            .nodes
            .iter()
            .find(|n| n.parent.is_none() && n.element_name().is_some())
            .ok_or_else(bad)?;
        let name = root.element_name().unwrap();
        if name.local != "math"
            || name.namespace.as_deref() != Some(MML)
            || !arena
                .nodes
                .iter()
                .any(|n| n.parent.is_some() && n.element_name().is_some())
        {
            return Err(bad());
        }
        let mode = match root.attribute(None, "display") {
            None | Some("inline") => MathDisplay::Inline,
            Some("block") => MathDisplay::Block,
            _ => return Err(bad()),
        };
        let occurrence = MathOccurrence {
            index: safe(out.len()),
            resolved_field: Some(safe(i)),
            owner: f.owner_placement,
            placement: f.field_placement,
            boundary: f.insertion_boundary,
            source,
            mode,
            mathml_hash: digest(mathml.as_bytes()),
        };
        spend(left, 320)?;
        out.push(MathRequest {
            source_kind: f.kind,
            diagnostics: vec![],
            occurrence,
            mathml,
        });
    }
    Ok(out)
}
// A comparison operator may begin a word that happens to spell an element name.
// Require an actual XML element (or declaration), including namespaced/fragment roots.
fn contains_xml_payload(tex: &str) -> bool {
    use quick_xml::{Reader, events::Event};
    if !tex.contains('<') {
        return false;
    }
    let mut reader = Reader::from_str(tex);
    loop {
        match reader.read_event() {
            Ok(Event::End(_) | Event::Empty(_) | Event::Decl(_)) => return true,
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}
pub(super) fn validate(
    s: &ProjectionPreparation,
    math: &[MathSupplement],
    left: &mut u64,
) -> Result<Vec<usize>> {
    let n = s.math_requests.len();
    spend(left, n.saturating_mul(16))?;
    let mut ordered = vec![None; n];
    for (i, x) in math.iter().enumerate() {
        let bad = |message| at("invalid_math_supplement", message, &x.occurrence.source);
        let k = idx(x.occurrence.index);
        if x.preparation != s.id
            || x.generation != s.generation
            || x.model_hash != s.model_hash
            || x.profile_hash != s.profile_hash
            || s.math_requests
                .get(k)
                .is_none_or(|r| r.occurrence != x.occurrence)
        {
            return Err(bad("Stale or foreign mathematical occurrence"));
        }
        let tex = x.tex.trim();
        if x.status != MathConversionStatus::Qualified
            || x.converter.trim().is_empty()
            || x.converter_version.trim().is_empty()
            || tex.is_empty()
            || tex.contains('\0')
            || contains_xml_payload(tex)
            || tex.starts_with('$') && tex.ends_with('$')
            || tex.starts_with("\\(") && tex.ends_with("\\)")
            || tex.starts_with("\\[") && tex.ends_with("\\]")
            || x.diagnostics
                .iter()
                .any(|d| matches!(d.severity, Severity::Error))
        {
            return Err(bad(
                "An identified successful converter must return nonempty undelimited TeX",
            ));
        }
        if ordered[k].replace(i).is_some() {
            return Err(bad("Duplicate mathematical supplement"));
        }
    }
    ordered
        .into_iter()
        .enumerate()
        .map(|(i, k)| {
            k.ok_or_else(|| {
                at(
                    "missing_math_supplement",
                    "Selected mathematical field requires qualified TeX",
                    &s.math_requests[i].occurrence.source,
                )
            })
        })
        .collect()
}
