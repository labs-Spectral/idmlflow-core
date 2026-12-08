use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::borrow::Cow;
fn alternative<'a>(s: &Source<'a>, v: &EditorialMedia) -> Option<&'a str> {
    let label = s
        .child(v.shape_node, "Properties")
        .and_then(|p| s.child(p, "Label"))
        .and_then(|p| {
            s.children[idx(p)].iter().find_map(|&i| {
                (s.native.attr(i, "Key") == Some("letex:altText"))
                    .then(|| s.native.attr(i, "Value"))
                    .flatten()
            })
        });
    label
        .or_else(|| {
            s.child(v.shape_node, "ObjectExportOption")
                .and_then(|o| s.native.attr(o, "CustomAltText"))
        })
        .filter(|s| !s.is_empty() && *s != "$ID/")
        .or_else(|| s.native.attr(v.graphic_node, "CustomAltText"))
}
pub(super) fn resources(
    s: &Source,
    m: &MappedDocument,
    e: &EditorialDocument,
    cache: &crate::resources::Cache,
    target: &ProjectionTarget,
    math: &mut Vec<MathRequest>,
    left: &mut u64,
) -> Result<Vec<ProjectionResource>> {
    use MediaPlaceholder::*;
    let pkg = s.native.package;
    let mut out = vec![];
    let mut needs = BTreeMap::new();
    let mut authorized = BTreeSet::new();
    let mut charged = BTreeSet::new();
    let mut remaining_cache = pkg.metadata.limits.max_media_cache_bytes.get();
    for v in &e.media {
        if m.selected_placements.binary_search(&v.placement).is_err() {
            continue;
        }
        let source = s.native.source(v.graphic_node, left)?;
        let alt = alternative(s, v);
        let origin_bytes = match &v.origin {
            Some(MediaOrigin::Manifest(id)) => id.0.len(),
            Some(MediaOrigin::Package(path)) => path.len(),
            _ => 0,
        };
        spend(
            left,
            400usize
                .saturating_add(alt.map_or(0, str::len))
                .saturating_add(v.original_reference.as_ref().map_or(0, String::len))
                .saturating_add(origin_bytes),
        )?;
        let mut r = ProjectionResource {
            placement: v.placement,
            graphic_node: v.graphic_node,
            shape_node: v.shape_node,
            source,
            origin: v.origin.clone(),
            matched_by: v.matched_by,
            original_reference: v.original_reference.clone(),
            caption_node: v.caption_node,
            alternative: alt.map(str::to_owned),
            placeholder: v.unavailable,
            path: None,
            media_type: None,
            sha256: None,
            bytes: None,
        };
        let kind = s.native.name(v.graphic_node);
        if let Some(origin) = &v.origin {
            let mut path = None;
            let bytes: Option<Cow<'_, [u8]>> = match origin {
                MediaOrigin::Manifest(id) => {
                    let entry = cache
                        .entry(&pkg.metadata.manifest, id)
                        .ok_or_else(|| invalid("Missing manifest identity"))?;
                    path = Some(entry.relative_path.as_str());
                    authorized.insert(id);
                    if let Some(&reason) = target.unavailable_resources.get(id) {
                        r.placeholder = Some(reason);
                        None
                    } else if let Err(reason) =
                        crate::hub::expected_format(&entry.relative_path, kind == "Image")
                    {
                        r.placeholder = Some(reason);
                        None
                    } else if !charged.contains(id) && entry.byte_length.get() > remaining_cache {
                        r.placeholder = Some(Budget);
                        None
                    } else {
                        if charged.insert(id) {
                            remaining_cache -= entry.byte_length.get();
                        }
                        match cache.get(id) {
                            Some(b) => Some(Cow::Borrowed(b)),
                            None => {
                                if let std::collections::btree_map::Entry::Vacant(slot) =
                                    needs.entry(id)
                                {
                                    spend(left, id.0.len() + 128)?;
                                    slot.insert(ResourceNeed {
                                        resource_id: id.clone(),
                                        max_bytes: entry.byte_length,
                                        purpose: ResourcePurpose::Image,
                                    });
                                }
                                None
                            }
                        }
                    }
                }
                MediaOrigin::Package(name) => {
                    path = Some(name);
                    pkg.parts.get(name).map(|b| Cow::Borrowed(b.as_slice()))
                }
                MediaOrigin::Embedded(node) => {
                    if let Some(data) = s
                        .child(*node, "Properties")
                        .and_then(|p| s.child(p, "Contents"))
                    {
                        let mut encoded = s.text(data, left)?;
                        encoded.retain(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'));
                        spend(left, encoded.len())?;
                        STANDARD.decode(encoded).ok().map(Cow::Owned)
                    } else {
                        None
                    }
                }
            };
            if kind == "WMF" && matches!(origin, MediaOrigin::Embedded(_)) && bytes.is_none() {
                return Err(at(
                    "invalid_math_field",
                    "Embedded equation has no valid WMF data",
                    &r.source,
                ));
            }
            if let Some(bytes) = bytes {
                if kind == "WMF"
                    && matches!(origin, MediaOrigin::Embedded(_))
                    && let Some(comment) = crate::math::equation_comment(&bytes)
                {
                    spend(left, bytes.len())?;
                    let mut limits = pkg.metadata.limits.clone();
                    limits.max_artifact_bytes = limits.max_artifact_bytes.min(
                        (*left)
                            .try_into()
                            .map_err(|_| EngineError::limit("Equation construction"))?,
                    );
                    reserve_source(left, &r.source.part, r.source.native_id.as_deref())?;
                    let eq =
                        crate::math::convert_native_wmf(comment, bytes.len(), &limits, &r.source)?;
                    let diagnostics = eq.diagnostics;
                    let eq = eq.value;
                    spend(left, eq.mathml.len() + 320)?;
                    math.push(MathRequest {
                        source_kind: MathSourceKind::EmbeddedWmf,
                        diagnostics,
                        occurrence: MathOccurrence {
                            index: safe(math.len()),
                            resolved_field: None,
                            owner: s.anchor(v.placement, v.shape_node).unwrap_or(v.placement),
                            placement: v.placement,
                            boundary: v.placement,
                            source: r.source,
                            mode: eq.display,
                            mathml_hash: digest(eq.mathml.as_bytes()),
                        },
                        mathml: eq.mathml,
                    });
                    continue;
                }
                match crate::hub::expected_format(
                    path.or(v.original_reference.as_deref()).unwrap_or(""),
                    kind == "Image",
                )
                .and_then(|expected| crate::hub::admit_image(&bytes, expected))
                {
                    Ok(mime) => {
                        spend(left, 160 + path.map_or(80, str::len) + mime.len())?;
                        let sha = digest(&bytes);
                        r.path = Some(path.map(str::to_owned).unwrap_or_else(|| {
                            format!("embedded/{sha}.{}", mime.strip_prefix("image/").unwrap())
                        }));
                        r.sha256 = Some(sha);
                        r.media_type = Some(mime.into());
                        if !matches!(origin, MediaOrigin::Manifest(_)) {
                            spend(left, bytes.len())?;
                            r.bytes = Some(bytes.into_owned());
                        }
                    }
                    Err(reason) => r.placeholder = Some(reason),
                }
            } else if r.placeholder.is_none() && !matches!(origin, MediaOrigin::Manifest(_)) {
                r.placeholder = Some(InvalidData);
            }
        }
        out.push(r);
    }
    if target
        .unavailable_resources
        .keys()
        .any(|k| !authorized.contains(k))
    {
        return Err(invalid("Unknown unavailable resource occurrence"));
    }
    if !needs.is_empty() {
        return Err(EngineError::ResourceRequired(needs.into_values().collect()));
    }
    Ok(out)
}
