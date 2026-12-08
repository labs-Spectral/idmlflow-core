//! Compatibility projection from the adopted Hub. Ordered stages follow the
//! executing hubxml2docbook() path in the pinned 1.3.2 wrapper.
pub(crate) mod notes;
pub(crate) mod serialize;
pub(crate) mod text;
mod typography;
mod unicode_props;
mod url_reflow;

use self::serialize::{Node, R};
use crate::{
    hub::serialize::{CSS, check_xml},
    names::{decode_wrapper_uri, wrapper_slug},
    *,
};
use std::collections::BTreeMap;

const PROFILE: &str = "idmlflow-docbook-v1";
const IDML: &str = "http://transpect.io/idml2xml";
pub(crate) fn validate(h: &HubDocument, o: &DocBookOptions) -> R<()> {
    let size = o
        .media
        .len()
        .saturating_add(o.raster.as_deref().map_or(0, str::len))
        .saturating_add(o.vector.as_deref().map_or(0, str::len));
    if size as u64 > h.limits.max_artifact_bytes.get() {
        return Err(EngineError::limit("DocBook options"));
    }
    for (name, value) in [("raster", &o.raster), ("vector", &o.vector)] {
        if value.as_deref().is_some_and(|v| v.contains(['/', '\\'])) {
            return Err(EngineError::new(
                "invalid_options",
                "docbook",
                "Expected a filename extension",
            )
            .in_part(name));
        }
    }
    if [
        Some(o.media.as_str()),
        o.raster.as_deref(),
        o.vector.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|v| !v.chars().all(::xml::common::is_xml10_char))
    {
        return Err(EngineError::new(
            "invalid_options",
            "docbook",
            "Media options must contain XML 1.0 characters",
        ));
    }
    Ok(())
}
fn fileref(old: &str, o: &DocBookOptions) -> String {
    let slash = old.rfind('/').map_or(0, |i| i + 1);
    let ext = old[slash..]
        .rfind('.')
        .map(|i| i + slash)
        .filter(|&i| old[slash..i].chars().any(|c| c != '.'))
        .unwrap_or(old.len());
    let base = decode_wrapper_uri(&old[..ext]);
    let (dir, filename) = base.rsplit_once('/').unwrap_or(("", &base));
    let extension = old[ext..].to_lowercase();
    let replacement = match extension.as_str() {
        ".tif" | ".tiff" | ".png" | ".jpg" | ".jpeg" | ".psd" => o.raster.as_deref(),
        ".svg" | ".eps" | ".ai" | ".pdf" => o.vector.as_deref(),
        _ => None,
    }
    .filter(|s| !s.is_empty());
    let suffix = replacement.map_or(extension, |r| format!(".{r}"));
    format!(
        "{}/{}{suffix}",
        if o.media.is_empty() { dir } else { &o.media },
        wrapper_slug(filename, 100)
    )
}
fn meta_diag() -> Diagnostic {
    Diagnostic {
        phase: "docbook".into(),
        severity: Severity::Info,
        code: "docbook_metadata_removed".into(),
        message: "The wrapper removed Hub info metadata from the derived article".into(),
        part: None,
        locator: None,
    }
}
pub(crate) fn convert(
    h: &HubDocument,
    g: &ReferenceGraph,
    o: &DocBookOptions,
) -> EngineResult<ArtifactSet> {
    validate(h, o)?;
    let input = notes::prepare(h)?;
    let mut doc = serialize::parse(h, &input.bytes)?;
    let ownership = notes::ownership(&input, &doc)?;
    let catalog = crate::style_overrides::catalog(
        h,
        &doc,
        OverridePolicy::HistoricalHeuristics,
        !o.ignore_overrides,
    )?;
    let slugs: BTreeMap<_, _> = catalog
        .styles
        .iter()
        .filter(|s| s.emitted_named_rule)
        .map(|s| (s.hub_name.as_str(), s.projected_role.as_str()))
        .collect();
    let mut roles = BTreeMap::new();
    if !o.ignore_overrides {
        for entry in &catalog.overrides {
            for u in &entry.uses {
                roles.insert(u.hub_node.get() as usize, entry.role.as_str());
            }
        }
    }
    let mut left = h.limits.max_artifact_bytes.get();
    let mut diags = h.diagnostics.clone();
    let root = doc
        .children
        .iter_mut()
        .find(|n| n.name().is_some())
        .ok_or_else(|| EngineError::new("invalid_hub", "docbook", "Missing root"))?;
    if !root.is("hub")
        && !(root.is("Body") && h.draft.effective_options.values["hub-version"] == "1.0")
    {
        return Err(EngineError::new(
            "unsupported_hub",
            "docbook",
            "Unknown Hub document root",
        ));
    }
    root.rename("article");
    root.set("version", "5.0".into());
    doc.edit(&mut |n| {
        if let XmlNodeKind::Element { attributes, .. } = &mut n.kind {
            for a in attributes {
                if a.name.namespace.is_none() && matches!(a.name.local.as_str(),"name" | "role")
                    && let Some(&slug) = slugs.get(a.value.as_str()) {
                    crate::xml::charge(&mut left,slug.len() as u64,"DocBook role names")?;
                    a.value=slug.into();
                }
            }
        }
        n.children.retain(|c| !matches!(&c.kind, XmlNodeKind::ProcessingInstruction { target, .. } if target == "xml-model"));
        text::css_spaces(n);
        Ok(())
    })?;
    doc.edit(&mut |n| {
        if let Some(label) = roles.get(&n.id) {
            let value = n
                .get(None, "role")
                .filter(|s| !s.is_empty())
                .map_or_else(|| label.to_string(), |s| format!("{s} {label}"));
            n.set("role", value);
        }
        n.children.retain(|c| {
            if c.is("info") {
                diags.push(meta_diag());
                return false;
            }
            c.get(None, "remap") != Some("idml2xml:control")
                && !c
                    .name()
                    .is_some_and(|q| q.namespace.as_deref() == Some(CSS))
        });
        if let XmlNodeKind::Element { attributes, .. } = &mut n.kind {
            attributes.retain(|a| !matches!(a.name.namespace.as_deref(), Some(CSS | IDML)));
        }
        Ok(())
    })?;
    let mut media_references = vec![];
    doc.edit(&mut |n| {
        if n.is("mediaobject") || n.is("inlinemediaobject") {
            // D010 selects the first image only. An inline equation can legitimately
            // carry MathML without a fileref; never borrow a neighboring image.
            fn first_image(n: &mut Node) -> Option<&mut Node> {
                if n.is("imagedata") {
                    return Some(n);
                }
                n.children.iter_mut().find_map(first_image)
            }
            if let Some(image) = first_image(n)
                && let Some(old) = image.get(None, "fileref")
            {
                crate::xml::charge(
                    &mut left,
                    (old.len().saturating_mul(4)
                        + o.media.len()
                        + o.vector.as_deref().map_or(0, str::len)
                        + o.raster.as_deref().map_or(0, str::len)
                        + 128) as u64,
                    "DocBook media references",
                )?;
                let new = fileref(old, o);
                let id = image.get(Some(hub::serialize::XML), "id");
                let m = id
                    .and_then(|k| h.media_ids.get(k))
                    .map(|&i| &h.draft.media.placements[i]);
                media_references.push(DocBookMediaReference {
                    image_id: id.map(Into::into),
                    hub_reference: old.into(),
                    docbook_reference: new.clone(),
                    source: m.map(|m| m.source.clone()),
                    original_reference: m.and_then(|m| m.original_reference.clone()),
                    origin: m.and_then(|m| m.resource.origin.clone()),
                    placeholder: m.and_then(|m| m.resource.placeholder),
                    asset_name: m
                        .and_then(|m| m.resource.asset)
                        .map(|i| h.draft.media.assets[i.get() as usize].name.clone()),
                });
                image.set("fileref", new);
            }
        }
        if n.is("tab") {
            n.rename("phrase");
            let value = n
                .get(None, "role")
                .map_or_else(|| "converted-tab".into(), |s| format!("{s} converted-tab"));
            n.set("role", value);
        }
        Ok(())
    })?;
    notes::relocate(&mut doc, h, g, ownership, &mut diags)?;
    doc.edit(&mut |n| {
        text::breaks(n, o.linebreaks);
        Ok(())
    })?;
    let mut growth = serialize::remaining(&doc, &h.limits)?;
    let bindings = serialize::phrase_bindings(&doc, &mut left)?;
    doc.edit(&mut |n| {
        if n.is("para") && n.children.is_empty() {
            xml::charge(&mut growth.nodes_left, 1, "DocBook generated nodes")?;
            xml::charge(
                &mut growth.text_left,
                hub::serialize::DB.len() as u64,
                "DocBook generated text",
            )?;
            n.children.push(Node::element("br"));
        }
        let mut children = vec![];
        for mut c in std::mem::take(&mut n.children) {
            let changed = bindings.get(&c.id).map(Vec::as_slice).unwrap_or(&[]);
            // A direct text node cannot carry a scope declaration of its own.
            if c.is("phrase")
                && c.attrs().is_empty()
                && (changed.is_empty() || c.children.iter().all(|child| child.name().is_some()))
            {
                for &index in changed {
                    let binding = &c.namespaces[index];
                    for child in &mut c.children {
                        if !child.namespaces.iter().any(|d| d.prefix == binding.prefix) {
                            xml::charge(
                                &mut left,
                                (64 + binding.prefix.len() + binding.uri.len()) as u64,
                                "DocBook promoted bindings",
                            )?;
                            xml::charge(&mut growth.nodes_left, 1, "DocBook generated nodes")?;
                            xml::charge(
                                &mut growth.text_left,
                                binding.uri.len() as u64,
                                "DocBook generated text",
                            )?;
                            child.namespaces.push(binding.clone());
                        }
                    }
                }
                children.extend(c.children)
            } else {
                children.push(c)
            }
        }
        n.children = children;
        Ok(())
    })?;
    if o.typography {
        // The optional typography stage reparses serialized XML, coalescing
        // adjacent text exposed by br removal and phrase unwrapping.
        doc.edit(&mut |n| {
            let mut children: Vec<Node> = vec![];
            for c in std::mem::take(&mut n.children) {
                if let Some(s) = c.value()
                    && let Some(Node {
                        kind: XmlNodeKind::Text { value },
                        ..
                    }) = children.last_mut()
                {
                    value.push_str(s);
                } else {
                    children.push(c);
                }
            }
            n.children = children;
            Ok(())
        })?;
        doc.edit(&mut |n| {
            if let Some(s) = n.value() {
                n.kind = XmlNodeKind::Text {
                    value: typography::rewrite(s, o.thin_spaces, &mut growth.text_left)?,
                };
            }
            Ok(())
        })?;
    }
    let bindings = serialize::phrase_bindings(&doc, &mut left)?;
    doc.edit(&mut |n| {
        text::phrases(n, &bindings);
        if n.is("br") && n.attrs().is_empty() && n.children.is_empty() {
            xml::charge(&mut growth.nodes_left, 1, "DocBook generated nodes")?;
            n.rename("simpara");
            n.children
                .push(Node::leaf(XmlNodeKind::ProcessingInstruction {
                    target: "asciidoc-br".into(),
                    data: None,
                }));
        }
        Ok(())
    })?;
    serialize::prune_bindings(&mut doc)?;
    let mut artifact_limit = h.limits.max_artifact_bytes.get();
    for a in &h.draft.media.assets {
        crate::xml::charge(
            &mut artifact_limit,
            a.bytes.len() as u64,
            "DocBook resource set",
        )?;
    }
    let bytes = serialize::emit(&doc, artifact_limit, serialize::remaining(&doc, &h.limits)?)?;
    check_xml(&bytes, &h.limits, true)?;
    let mut artifacts = vec![Artifact {
        kind: ArtifactKind::DocBookXml,
        name: "article.xml".into(),
        media_type: "application/docbook+xml".into(),
        bytes,
        source: None,
    }];
    artifacts.extend(h.draft.media.assets.iter().cloned());
    let mut out = OperationOutput::new(ArtifactSet {
        artifacts,
        media_references,
        source_hash: h.source_hash.clone(),
        diagnostics: diags.clone(),
        effective_options: EffectiveOptions {
            entrypoint: PROFILE.into(),
            values: serde_json::from_value(serde_json::to_value(o).unwrap()).unwrap(),
        },
    });
    out.diagnostics = diags;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rewrites_only_media_references_and_reproduces_segment_slugs() {
        let opts = DocBookOptions {
            media: String::new(),
            vector: Some("svg".into()),
            raster: Some("png".into()),
            ..Default::default()
        };
        assert_eq!(
            fileref("file:/Docs%20A/V%C3%A9lo%E2%80%99gris.AI", &opts),
            "file:/Docs A/Velo_gris.svg"
        );
        assert_eq!(fileref("a/b%20c%ZZ.TIFF", &opts), "a/b_cZZ.png");
        assert_eq!(fileref("a/pic.webP", &opts), "a/pic.webp");
        assert_eq!(wrapper_slug("$ École-A_B: c,d;e f", 5), "Ecole_A_B_c_d");
    }
}
