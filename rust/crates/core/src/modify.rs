//! Transactional package export from an immutable compound and its original part manifest.
use super::extensions::{Fields, apply_edits, invalid};
use super::*;
use crate::{
    artifact_writer::Output,
    compound::{node_base, resolve_path},
    hub::serialize::{Writer, declaration, qualified},
    xml::XmlBudget,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::btree_map::Entry, io::Write, sync::Arc};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// A registered native transform must be deterministic and replayable. All output travels
/// through its returned edits and context. Hosts may preflight or replay a late resource need.
pub trait RustTransform: Send + Sync {
    fn name(&self) -> &str;
    fn version(&self) -> &str;
    fn transform(
        &self,
        context: &mut TransformContext<'_>,
        parameters: &TransformParameters,
    ) -> Result<Vec<CompoundEdit>, EngineError>;
}
pub struct TransformContext<'a> {
    fields: &'a Fields,
    compound: &'a CompoundDocument,
    package: &'a Package,
    cache: &'a resources::Cache,
    sources: &'a BTreeMap<String, XmlArena>,
    outputs: &'a mut Vec<Artifact>,
    names: &'a mut BTreeSet<String>,
    remaining: &'a mut u64,
}
impl TransformContext<'_> {
    pub fn content(&self) -> &[ContentField] {
        &self.fields.content
    }
    pub fn compound(&self) -> &CompoundDocument {
        self.compound
    }
    pub fn references(&self) -> &[PartReference] {
        &self.fields.references
    }
    pub fn xml_part(&self, path: &str) -> Result<&XmlArena, EngineError> {
        self.package
            .xml
            .get(path)
            .map(AsRef::as_ref)
            .ok_or_else(|| invalid("Unknown compound XML part"))
    }
    pub fn additional_source(&self, name: &str) -> Result<&XmlArena, EngineError> {
        self.sources
            .get(name)
            .ok_or_else(|| invalid("Unknown transform input"))
    }
    pub fn reject(message: &str) -> EngineError {
        invalid(message)
    }
    pub fn resource(&self, id: &ResourceId) -> Result<&[u8], EngineError> {
        let e = self
            .cache
            .entry(&self.package.metadata.manifest, id)
            .ok_or_else(|| invalid("Resource outside document manifest"))?;
        if e.byte_length.get() > self.package.metadata.limits.max_media_cache_bytes.get() {
            return Err(EngineError::limit("Transform resource"));
        }
        self.cache.get(id).ok_or_else(|| {
            EngineError::ResourceRequired(vec![ResourceNeed {
                resource_id: id.clone(),
                purpose: ResourcePurpose::Transform,
                max_bytes: e.byte_length,
            }])
        })
    }
    /// Stage an opaque secondary file in the returned artifact set, outside the IDML archive.
    pub fn emit(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), EngineError> {
        if self.outputs.len() as u64 >= self.package.metadata.limits.max_entries.get() {
            return Err(EngineError::limit("Secondary artifacts"));
        }
        let mut available = *self.remaining;
        xml::charge(
            &mut available,
            bytes.len() as u64 + 1,
            "Secondary payload and array separator",
        )?;
        // Bound the borrowed name before any normalization, allocation or insertion.
        if name.len() as u64 > available {
            return Err(EngineError::limit("Secondary artifact name"));
        }
        checked_path(name)?;
        if matches!(name, "modified.idml" | "modify-report.json") || self.names.contains(name) {
            return Err(invalid("Repeated artifact name"));
        }
        let mut file = artifact(
            ArtifactKind::TransformArtifact,
            "",
            "application/octet-stream",
            vec![],
        );
        // The empty name in the skeleton already occupies two JSON quotes. Size the
        // escaped, borrowed name with that space available before making either copy.
        let fixed = editorial::size(&file, available)
            .map_err(|_| EngineError::limit("Secondary artifact metadata"))?;
        let name_budget = available - fixed + 2;
        let encoded = editorial::size(&name, name_budget)
            .map_err(|_| EngineError::limit("Secondary artifact name"))?;
        file.name = name.into();
        file.bytes = bytes;
        self.names.insert(file.name.clone());
        self.outputs.push(file);
        *self.remaining = name_budget - encoded;
        Ok(())
    }
}
fn artifact(kind: ArtifactKind, name: &str, mime: &str, bytes: Vec<u8>) -> Artifact {
    Artifact {
        kind,
        name: name.into(),
        media_type: mime.into(),
        bytes,
        source: None,
    }
}
fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
}
fn checked_path(path: &str) -> Result<(), EngineError> {
    if path.contains([':', '\\'])
        || path.chars().any(char::is_control)
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return Err(invalid("Expected a normalized relative file path"));
    }
    Ok(())
}
fn package_ref(n: &XmlNode) -> bool {
    n.element_name()
        .is_some_and(|q| q.namespace.as_deref() == Some(crate::compound::PACKAGING))
        && n.attribute(None, "src").is_some()
}
fn relative_uri(from: &str, to: &str) -> String {
    let mut dir: Vec<_> = from.split('/').collect();
    dir.pop();
    let dest: Vec<_> = to.split('/').collect();
    let common = dir.iter().zip(&dest).take_while(|(a, b)| a == b).count();
    let mut s = "../".repeat(dir.len() - common);
    s.push_str(&crate::names::virtual_uri(&dest[common..].join("/"))["idml:/".len()..]);
    s
}
/// Only fold a directory base when every consumer is a known native link. Foreign
/// content can use its base for arbitrary URI-valued attributes or character data.
fn image_directory(arena: &XmlArena, index: usize) -> Option<&str> {
    let image = &arena.nodes[index];
    let q = image.element_name()?;
    let base = image.attribute(Some(hub::serialize::XML), "base")?;
    if q.namespace.is_some()
        || q.local != "Image"
        || base.starts_with('/')
        || !base.ends_with('/')
        || base.contains([':', '?', '#', '\\'])
        || image.attributes().iter().any(|a| {
            !(a.name.namespace.as_deref() == Some(hub::serialize::XML) && a.name.local == "base"
                || a.name.namespace.is_none() && a.name.local == "Self")
        })
    {
        return None;
    }
    for child in &arena.nodes[index + 1..] {
        let parent = child.parent.map(|n| n.get() as usize);
        if parent.is_none_or(|p| p < index) {
            break;
        }
        if parent != Some(index) {
            return None;
        }
        match &child.kind {
            XmlNodeKind::Element { name, attributes }
                if name.namespace.is_none()
                    && name.local == "Link"
                    && attributes.iter().all(|a| {
                        a.name.namespace.is_none()
                            && matches!(a.name.local.as_str(), "Self" | "LinkResourceURI")
                    }) =>
            {
                ()
            }
            XmlNodeKind::Text { value } if value.trim().is_empty() => (),
            XmlNodeKind::Comment { .. } => (),
            _ => return None,
        }
    }
    Some(base)
}
fn has_uri_scheme(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once(':') else {
        return false;
    };
    scheme
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
}
pub(super) fn part_xml(
    p: &Package,
    path: &str,
    export: Option<&ModifyExport>,
) -> Result<Vec<u8>, EngineError> {
    let arena = &p.xml[path];
    let mut w = Writer::new(
        p.metadata
            .limits
            .max_part_bytes
            .get()
            .min(p.metadata.limits.max_expanded_bytes.get()),
    );
    let mut stack: Vec<(usize, String, Option<&str>)> = vec![];
    for (i, n) in arena.nodes.iter().enumerate() {
        let parent = n.parent.map(|s| s.get() as usize);
        while stack.last().map(|s| s.0) != parent {
            let (_, tag, _) = stack.pop().ok_or_else(|| invalid("Invalid XML tree"))?;
            w.close(&tag)?;
        }
        let Some(q) = n.element_name() else {
            w.leaf(n)?;
            continue;
        };
        let directory = export.and_then(|_| image_directory(arena, i));
        let parent_directory = stack.last().and_then(|n| n.2);
        // An authored base on a leaf inclusion can be expressed entirely by its src.
        // Keep any opaque scope intact, including on mixed native/foreign elements.
        let fold_inclusion = export.is_some()
            && package_ref(n)
            && n.attribute(Some(hub::serialize::XML), "base").is_some()
            && n.attributes().len() == 2
            && !arena
                .nodes
                .get(i + 1)
                .is_some_and(|child| child.parent.is_some_and(|p| p.get() == i as u64));
        let name = qualified(q);
        w.open(&name)?;
        for d in &n.namespace_declarations {
            w.attr(&declaration(&d.prefix), &d.uri)?
        }
        for a in n.attributes() {
            let mut rewritten = None;
            if let Some(options) = export {
                if a.name.namespace.as_deref() == Some(hub::serialize::XML)
                    && a.name.local == "base"
                    && (directory.is_some() || fold_inclusion)
                {
                    continue;
                }
                if a.name.namespace.is_none() {
                    if q.local == "Link"
                        && options.disable_images == Some(true)
                        && a.name.local == "LinkResourceURI"
                    {
                        continue;
                    }
                    if let Some(base) = parent_directory
                        && q.local == "Link"
                        && a.name.local == "LinkResourceURI"
                        && !a.value.starts_with('/')
                        && !has_uri_scheme(&a.value)
                    {
                        // Leave dot segments and URI escapes intact. The destination document
                        // supplies its real origin, including for paths above the package root.
                        rewritten = Some(format!("{base}{}", a.value));
                    }
                    if a.name.local == "src" && fold_inclusion {
                        let resolved = node_base(arena, path, i)
                            .and_then(|base| resolve_path(&base, &a.value))
                            .ok_or_else(|| invalid("Invalid exported part reference"))?;
                        if !p.parts.contains_key(&resolved) {
                            return Err(invalid("Unknown exported part reference"));
                        }
                        let parent_base = match parent {
                            Some(j) => node_base(arena, path, j)
                                .ok_or_else(|| invalid("Invalid inclusion base"))?,
                            None => path.into(),
                        };
                        rewritten = Some(relative_uri(&parent_base, &resolved));
                    }
                }
            }
            w.attr(
                &qualified(&a.name),
                rewritten.as_deref().unwrap_or(&a.value),
            )?;
        }
        w.raw(">")?;
        stack.push((i, name, directory));
    }
    while let Some((_, q, _)) = stack.pop() {
        w.close(&q)?
    }
    Ok(w.finish())
}
/// Reapply the package-wide expansion and XML quotas to the complete candidate manifest.
pub(super) fn check_parts(p: &Package, dirty: &BTreeSet<String>) -> Result<(), EngineError> {
    if dirty.is_empty() {
        return Ok(());
    }
    let l = &p.metadata.limits;
    let mut expanded = l.max_expanded_bytes.get();
    let mut xml = XmlBudget {
        nodes_left: l.max_xml_nodes.get(),
        text_left: l.max_xml_text_bytes.get(),
    };
    for (name, bytes) in &p.parts {
        xml::charge(
            &mut expanded,
            bytes.len() as u64,
            "Modified package expansion",
        )?;
        if p.xml.contains_key(name) {
            XmlArena::parse(bytes, l, &mut xml).map_err(|e| e.in_part(name))?;
        }
    }
    Ok(())
}
/// A branch shares the original archive, metadata and unchanged part values.
pub(super) fn index_charge(p: &Package, limit: u64) -> Result<u64, EngineError> {
    let mut remaining = limit;
    for name in p.parts.keys().chain(p.xml.keys()) {
        xml::charge(
            &mut remaining,
            96 + name.len() as u64,
            "Package branch indexes",
        )?;
    }
    Ok(limit - remaining)
}
pub(super) struct Draft {
    package: Package,
    managed: BTreeSet<String>,
    secondary: Vec<Artifact>,
    remaining: u64,
}
impl Engine {
    pub fn register_transform(
        &mut self,
        t: impl RustTransform + 'static,
    ) -> Result<(), EngineError> {
        if !token(t.name()) || !token(t.version()) {
            return Err(invalid("Invalid transform identity"));
        }
        match self.transforms.entry((t.name().into(), t.version().into())) {
            Entry::Vacant(slot) => {
                slot.insert(Box::new(t));
                Ok(())
            }
            Entry::Occupied(_) => Err(invalid("Transform version is already registered")),
        }
    }
    pub(super) fn modify_draft(
        &self,
        id: CompoundId,
        req: &ModifyRequest,
    ) -> Result<Draft, EngineError> {
        let c = self.compound_document(id)?.value;
        let state = &self.documents[&StageRef::Compound(id).document()];
        let limits = &state.package.metadata.limits;
        let limit = limits.max_artifact_bytes.get();
        let mut remaining = limit;
        if let Some(reserved) = req.reserved_artifact_bytes {
            xml::charge(
                &mut remaining,
                reserved.get(),
                "Reserved modify artifact bytes",
            )?;
        }
        editorial::size(req, limit)?;
        let source = state.compound_package(id);
        index_charge(source, limit)?;
        let mut package = source.clone();
        let directory = req
            .export
            .output_directory
            .strip_suffix('/')
            .ok_or_else(|| invalid("Export directory must end with slash"))?;
        checked_path(directory)?;
        if req.transforms.len() as u64 > limits.max_entries.get()
            || req.sources.len() as u64 > limits.max_entries.get()
        {
            return Err(EngineError::limit("Transform inputs"));
        }
        let mut sources = BTreeMap::new();
        let mut xml = XmlBudget {
            nodes_left: limits.max_xml_nodes.get(),
            text_left: limits.max_xml_text_bytes.get(),
        };
        let mut expanded = limits.max_expanded_bytes.get();
        for input in &req.sources {
            if !token(&input.name) || sources.contains_key(&input.name) {
                return Err(invalid("Invalid or duplicate additional source"));
            }
            if input.xml.len() as u64 > limits.max_part_bytes.get() {
                return Err(EngineError::limit("Additional XML source"));
            }
            xml::charge(
                &mut expanded,
                input.xml.len() as u64,
                "Additional source expansion",
            )?;
            sources.insert(
                input.name.clone(),
                XmlArena::parse(input.xml.as_bytes(), limits, &mut xml)?,
            );
        }
        let mut candidate = None;
        let mut secondary = vec![];
        let mut names = BTreeSet::new();
        for call in &req.transforms {
            let transform = self
                .transforms
                .get(&(call.name.clone(), call.version.clone()))
                .ok_or_else(|| invalid("Unknown registered transform version"))?;
            let view = candidate.as_ref().unwrap_or(c);
            let fields = Fields::new(view, &package, remaining)?;
            let edits = transform.transform(
                &mut TransformContext {
                    fields: &fields,
                    compound: view,
                    package: &package,
                    cache: &state.cache,
                    sources: &sources,
                    outputs: &mut secondary,
                    names: &mut names,
                    remaining: &mut remaining,
                },
                &call.parameters,
            )?;
            editorial::size(&edits, remaining)?;
            if !edits.is_empty() {
                candidate = Some(apply_edits(id, &mut package, view, edits, remaining)?);
            }
        }
        let managed = candidate
            .as_ref()
            .unwrap_or(c)
            .parts
            .iter()
            .cloned()
            .collect();
        Ok(Draft {
            package,
            managed,
            secondary,
            remaining,
        })
    }
    pub fn modify(
        &mut self,
        id: CompoundId,
        mut request: ModifyRequest,
    ) -> EngineResult<ArtifactSet> {
        if request.export.disable_images.is_none() {
            let effective = &self.compound_document(id)?.value.effective_options;
            request.export.disable_images = Some(
                effective
                    .values
                    .get("disable-images")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            );
        }
        let draft = self.modify_draft(id, &request)?;
        export(draft, &request)
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestEntry<'a> {
    name: &'a str,
    href: String,
    sha256: String,
}
fn export(mut d: Draft, request: &ModifyRequest) -> EngineResult<ArtifactSet> {
    let mut dirty = BTreeSet::new();
    for path in &d.managed {
        let arena = &d.package.xml[path];
        let mut rewrite = false;
        for (i, n) in arena.nodes.iter().enumerate() {
            rewrite |= n.attribute(Some(hub::serialize::XML), "base").is_some()
                || (request.export.disable_images == Some(true)
                    && n.element_name().is_some_and(|q| q.local == "Link")
                    && n.attribute(None, "LinkResourceURI").is_some());
            if package_ref(n) {
                let src = n.attribute(None, "src").unwrap();
                let target = node_base(arena, path, i)
                    .and_then(|base| resolve_path(&base, src))
                    .ok_or_else(|| invalid("Invalid package inclusion"))?;
                if !d.package.parts.contains_key(&target) {
                    return Err(invalid("Missing package inclusion"));
                }
            }
        }
        if rewrite {
            let bytes = part_xml(&d.package, path, Some(&request.export))?;
            d.package.parts.insert(path.clone(), Arc::new(bytes));
            dirty.insert(path.clone());
        }
    }
    check_parts(&d.package, &dirty)?;
    let m = &d.package.metadata;
    let prefix_len = crate::names::uri_path_len(&request.export.output_directory);
    if prefix_len > d.remaining {
        return Err(EngineError::limit("Encoded export directory"));
    }
    let encoded_dir = crate::names::virtual_uri(&request.export.output_directory);
    let prefix = encoded_dir
        .strip_prefix("idml:/")
        .expect("virtual path prefix");
    let mut manifest = vec![];
    let mut left = d.remaining;
    for name in &m.entry_order {
        if let Some(b) = d.package.parts.get(name) {
            xml::charge(
                &mut left,
                192 + prefix_len + crate::names::uri_path_len(name),
                "Export manifest",
            )?;
            let uri = crate::names::virtual_uri(name);
            manifest.push(ManifestEntry {
                name,
                href: format!("{prefix}{}", &uri[6..]),
                sha256: format!("{:x}", Sha256::digest(b.as_slice())),
            });
        }
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Report<'a> {
        schema_version: u32,
        source_hash: &'a str,
        transforms: &'a [TransformCall],
        sources: BTreeMap<&'a str, String>,
        export: &'a ModifyExport,
        files: Vec<ManifestEntry<'a>>,
    }
    let report = Report {
        schema_version: 1,
        source_hash: &m.source_hash,
        transforms: &request.transforms,
        sources: request
            .sources
            .iter()
            .map(|s| {
                (
                    s.name.as_str(),
                    format!("{:x}", Sha256::digest(s.xml.as_bytes())),
                )
            })
            .collect(),
        export: &request.export,
        files: manifest,
    };
    let artifacts = vec![
        artifact(
            ArtifactKind::Idml,
            "modified.idml",
            "application/vnd.adobe.indesign-idml-package",
            vec![],
        ),
        artifact(
            ArtifactKind::ModifyReport,
            "modify-report.json",
            "application/json",
            vec![],
        ),
    ];
    let mut result = ArtifactSet {
        artifacts,
        media_references: vec![],
        source_hash: m.source_hash.clone(),
        effective_options: EffectiveOptions {
            entrypoint: "modify-v1".into(),
            values: [
                (
                    "disable-images".into(),
                    request.export.disable_images.into(),
                ),
                (
                    "output-directory".into(),
                    request.export.output_directory.clone().into(),
                ),
            ]
            .into(),
        },
        diagnostics: vec![],
    };
    let metadata = editorial::size(&result, d.remaining)
        .map_err(|_| EngineError::limit("Modify artifact metadata"))?;
    d.remaining -= metadata;
    let mut out = Output::new(d.remaining);
    let r = serde_json::to_writer(&mut out, &report);
    out.result_for(r, "modify_serialization", "modify")?;
    let report = out.finish();
    d.remaining -= report.len() as u64;
    let mut out = Output::new(d.remaining.min(m.limits.max_package_bytes.get()));
    let r = (|| -> zip::result::ZipResult<()> {
        let mut zip = ZipWriter::new(&mut out);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        // IDML readers expect the uncompressed mimetype first.
        let order = m
            .entry_order
            .iter()
            .filter(|p| p.as_str() == "mimetype")
            .chain(m.entry_order.iter().filter(|p| p.as_str() != "mimetype"));
        for name in order {
            if m.parts[name].directory {
                zip.add_directory(name, options)?;
            } else {
                zip.start_file(name, options)?;
                zip.write_all(&d.package.parts[name])?;
            }
        }
        zip.finish()?;
        Ok(())
    })();
    out.result_for(r, "modify_serialization", "modify")?;
    result.artifacts[0].bytes = out.finish();
    result.artifacts[1].bytes = report;
    result.artifacts.extend(d.secondary);
    Ok(OperationOutput::new(result))
}
