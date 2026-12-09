//! Media projection starts at selected tagged placements. Every original graphic and its
//! bytes remain reachable independently through the immutable compound/package arenas.
use super::*;
use crate::resources::{Cache, File, Files};
use base64::{Engine as _, engine::general_purpose::STANDARD};

fn child(s: &Source, parent: usize, name: &str) -> Option<usize> {
    s.children[parent]
        .iter()
        .copied()
        .find(|&i| s.name(i) == name)
}
fn descendant_path(s: &Source, parent: usize, path: &[&str]) -> Option<usize> {
    path.iter().try_fold(parent, |p, name| child(s, p, name))
}
fn copied(v: &str, b: &mut Budget) -> Result<String> {
    b.charge(v.len())?;
    Ok(v.to_owned())
}
fn label<'a>(s: &Source<'a>, shape: usize, key: &str) -> Option<&'a str> {
    let labels = descendant_path(s, shape, &["Properties", "Label"])?;
    s.children[labels]
        .iter()
        .copied()
        .find(|&i| s.name(i) == "KeyValuePair" && s.attr(i, "Key") == Some(key))
        .and_then(|i| s.attr(i, "Value"))
}
fn pair(value: &str) -> Option<[f64; 2]> {
    let mut parts = value.split_whitespace();
    let x: f64 = parts.next()?.parse().ok()?;
    let y: f64 = parts.next()?.parse().ok()?;
    (x.is_finite() && y.is_finite() && parts.next().is_none()).then_some([x, y])
}
pub(super) fn is_embedded(s: &Source, graphic: usize, link: Option<usize>) -> bool {
    match s.name(graphic) {
        "Image" | "EPS" => link.is_some_and(|i| s.attr(i, "StoredState") == Some("Embedded")),
        "WMF" => descendant_path(s, graphic, &["Properties", "Contents"]).is_some_and(|i| {
            s.xml[i + 1..s.end[i]].iter().any(|node| match &node.kind {
                XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => {
                    !value.trim().is_empty()
                }
                _ => false,
            })
        }),
        _ => false,
    }
}
fn dimensions(
    s: &Source,
    shape: usize,
    graphic: usize,
    fixed: bool,
    source: &SourceRef,
    diagnostics: &mut Vec<Diagnostic>,
    b: &mut Budget,
) -> Result<MediaDimensions> {
    let actual = s.attr(graphic, "ActualPpi");
    let mut result = MediaDimensions {
        actual_ppi: actual.map(|v| copied(v, b)).transpose()?,
        effective_ppi: s
            .attr(graphic, "EffectivePpi")
            .map(|v| copied(v, b))
            .transpose()?,
        fixed_layout: fixed,
        ..Default::default()
    };
    if s.name(shape) != "Rectangle" {
        return Ok(result);
    }
    let Some(array) = descendant_path(
        s,
        shape,
        &[
            "Properties",
            "PathGeometry",
            "GeometryPathType",
            "PathPointArray",
        ],
    ) else {
        return Ok(result);
    };
    let mut anchors = s.children[array]
        .iter()
        .copied()
        .filter(|&p| s.name(p) == "PathPointType")
        .map(|p| s.attr(p, "Anchor").and_then(pair));
    if let (Some(Some([x, y])), Some(Some([right, bottom]))) = (anchors.next(), anchors.nth(1)) {
        let w = if x > 0.0 && right < 0.0 {
            b.charge(256usize.saturating_add(source.part.len()))?;
            diagnostics.push(Diagnostic {
                phase: "media".into(),
                severity: Severity::Warning,
                code: "reversed_rectangle_geometry".into(),
                message: "Reversed horizontal rectangle anchors yield zero width".into(),
                part: Some(source.part.clone()),
                locator: Some(source.locator),
            });
            0.0
        } else {
            (right - x).abs()
        };
        let h = (bottom - y).abs();
        if w.is_finite() && h.is_finite() {
            result.shape_points = Some([w, h]);
        }
        let dpi = if s.name(graphic) == "Image" {
            actual.map(pair).unwrap_or(Some([150.0; 2]))
        } else {
            Some([150.0; 2])
        };
        if let Some([a, b]) = dpi {
            let pixels = [w * a / 72.0, h * b / 72.0];
            if pixels.iter().all(|n| n.is_finite()) {
                result.image_pixels = Some(pixels);
            }
        }
    }
    Ok(result)
}

pub(crate) fn expected_format(
    path: &str,
    native_image: bool,
) -> std::result::Result<Option<&'static str>, MediaPlaceholder> {
    if !native_image {
        return Err(MediaPlaceholder::NonEmbeddable);
    }
    let leaf = path.rsplit(['/', '\\']).next().unwrap_or("");
    let Some((_, ext)) = leaf
        .rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
    else {
        return Ok(None);
    };
    [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("gif", "image/gif"),
        ("webp", "image/webp"),
    ]
    .into_iter()
    .find_map(|(k, v)| ext.eq_ignore_ascii_case(k).then_some(Some(v)))
    .ok_or(MediaPlaceholder::NonEmbeddable)
}
#[path = "media/containers.rs"]
mod containers;
pub(crate) use containers::derivative_png;
use containers::{Container, classify};

pub(crate) fn admit_image(
    bytes: &[u8],
    expected: Option<&str>,
) -> std::result::Result<&'static str, MediaPlaceholder> {
    classify(bytes).admit(expected)
}

impl MediaResource {
    fn empty() -> Self {
        Self {
            origin: None,
            matched_by: None,
            asset: None,
            placeholder: None,
        }
    }
    fn unavailable(mut self, reason: MediaPlaceholder) -> Self {
        self.placeholder = Some(reason);
        self
    }
}

struct Projection<'a> {
    files: Files<'a>,
    cache: &'a Cache,
    preflight: bool,
    remaining_cache_bytes: u64,
    selected: BTreeSet<&'a ResourceId>,
    needs: BTreeMap<ResourceId, ResourceNeed>,
    // Multiple references can share bytes without sharing their alt, path or source identity.
    assets: BTreeMap<&'a str, SafeInteger>,
    embedded: BTreeMap<&'a str, Vec<(SafeInteger, Container)>>,
    output: HubMedia,
}
impl<'a> Projection<'a> {
    fn external(
        &mut self,
        reference: &str,
        image: bool,
        source: &SourceRef,
        b: &mut Budget,
    ) -> Result<MediaResource> {
        let mut result = MediaResource::empty();
        b.charge(
            reference
                .len()
                .saturating_add(source.part.len())
                .saturating_mul(20),
        )?;
        let (file, by) = match self.files.resolve(reference, &source.part) {
            Ok(f) => f,
            Err(reason) => return Ok(result.unavailable(reason)),
        };
        result.matched_by = Some(by);
        let (path, bytes, entry) = match file {
            File::Manifest(e) => {
                b.charge(e.resource_id.0.len())?;
                result.origin = Some(MediaOrigin::Manifest(e.resource_id.clone()));
                (
                    e.relative_path.as_str(),
                    self.cache.get(&e.resource_id),
                    Some(e),
                )
            }
            File::Package(path, bytes) => {
                result.origin = Some(MediaOrigin::Package(copied(path, b)?));
                (path, Some(bytes), None)
            }
        };
        let Ok(expected) = expected_format(path, image) else {
            return Ok(result.unavailable(MediaPlaceholder::NonEmbeddable));
        };
        if let Some(e) = entry {
            if !self.selected.contains(&e.resource_id) {
                let Some(remaining) = self.remaining_cache_bytes.checked_sub(e.byte_length.get())
                else {
                    return Ok(result.unavailable(MediaPlaceholder::Budget));
                };
                b.charge(64)?;
                self.selected.insert(&e.resource_id);
                self.remaining_cache_bytes = remaining;
            }
            if bytes.is_none() {
                if !self.needs.contains_key(&e.resource_id) {
                    b.charge(128usize.saturating_add(e.resource_id.0.len().saturating_mul(2)))?;
                    self.needs.insert(
                        e.resource_id.clone(),
                        ResourceNeed {
                            resource_id: e.resource_id.clone(),
                            purpose: ResourcePurpose::Image,
                            max_bytes: e.byte_length,
                        },
                    );
                }
                return Ok(result);
            }
        }
        if self.preflight {
            return Ok(result);
        }
        let bytes = bytes.expect("resolved in-package or cached bytes");
        result.asset = Some(if let Some(id) = self.assets.get(path) {
            *id
        } else {
            b.charge(bytes.len())?;
            let actual = match classify(bytes).admit(expected) {
                Ok(mime) => mime,
                Err(reason) => return Ok(result.unavailable(reason)),
            };
            b.charge(
                128usize
                    .saturating_add(bytes.len())
                    .saturating_add(path.len())
                    .saturating_add(source.part.len())
                    .saturating_add(source.native_id.as_ref().map_or(0, String::len)),
            )?;
            let id = safe(self.output.assets.len());
            self.output.assets.push(Artifact {
                kind: ArtifactKind::Media,
                name: format!("linked/{path}"),
                media_type: actual.into(),
                bytes: bytes.to_vec(),
                source: Some(source.clone()),
            });
            self.assets.insert(path, id);
            id
        });
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    fn embedded(
        &mut self,
        s: &Source<'a>,
        graphic: usize,
        uri: Option<&'a str>,
        fileref: &str,
        source: &SourceRef,
        decode: bool,
        b: &mut Budget,
    ) -> Result<MediaResource> {
        let mut result = MediaResource::empty();
        if self.preflight {
            return Ok(result);
        }
        let kind = s.name(graphic);
        let key = uri.filter(|_| kind != "WMF");
        let contents = descendant_path(s, graphic, &["Properties", "Contents"]);
        let encoded = contents
            .map(|i| s.text(i, b))
            .transpose()?
            .unwrap_or_default();
        let candidates = key
            .and_then(|k| self.embedded.get(k))
            .map_or(&[][..], Vec::as_slice);
        let mut identical = None;
        for &(index, container) in candidates {
            let previous = &self.output.embedded[index.get() as usize];
            b.charge(previous.base64.len().saturating_add(encoded.len()))?;
            if previous.content_type == kind
                && previous
                    .base64
                    .split_ascii_whitespace()
                    .flat_map(str::bytes)
                    .eq(encoded.split_ascii_whitespace().flat_map(str::bytes))
            {
                identical = Some((index, container));
                break;
            }
        }
        let conflicting = candidates
            .first()
            .is_some_and(|(first, _)| identical.is_none_or(|(id, _)| id != *first));
        let (index, container) = if let Some(result) = identical {
            result
        } else {
            let index = safe(self.output.embedded.len());
            let mut asset = None;
            let mut container = Container::Malformed;
            if decode && !encoded.is_empty() {
                // XML Schema base64Binary permits XML whitespace, not arbitrary punctuation.
                b.charge(encoded.len().saturating_mul(2).saturating_add(3))?;
                let compact: Vec<_> = encoded
                    .bytes()
                    .filter(|c| !matches!(c, b' ' | b'\n' | b'\r' | b'\t'))
                    .collect();
                if let Ok(bytes) = STANDARD.decode(compact)
                    && !bytes.is_empty()
                {
                    b.charge(
                        128usize
                            .saturating_add(fileref.len())
                            .saturating_add(source.part.len())
                            .saturating_add(source.native_id.as_ref().map_or(0, String::len)),
                    )?;
                    asset = Some(safe(self.output.assets.len()));
                    container = classify(&bytes);
                    let mime = container.media_type();
                    self.output.assets.push(Artifact {
                        kind: ArtifactKind::Media,
                        name: format!(
                            "embedded/{}.{}",
                            index.get(),
                            mime.split_once('/').unwrap().1
                        ),
                        media_type: mime.into(),
                        bytes,
                        source: Some(source.clone()),
                    });
                }
            }
            b.charge(
                192usize
                    .saturating_add(fileref.len())
                    .saturating_add(source.part.len())
                    .saturating_add(source.native_id.as_ref().map_or(0, String::len)),
            )?;
            self.output.embedded.push(EmbeddedMedia {
                source: source.clone(),
                content_type: kind.into(),
                fileref: fileref.into(),
                base64: encoded,
                asset,
            });
            if let Some(k) = key {
                b.charge(32)?;
                self.embedded.entry(k).or_default().push((index, container));
            }
            (index, container)
        };
        result.origin = Some(MediaOrigin::Embedded(index));
        if conflicting {
            return Ok(result.unavailable(MediaPlaceholder::Ambiguous));
        }
        let embedded = &self.output.embedded[index.get() as usize];
        if !decode {
            return Ok(result.unavailable(MediaPlaceholder::ExtractionDisabled));
        }
        let Some(asset) = embedded.asset else {
            return Ok(result.unavailable(MediaPlaceholder::InvalidData));
        };
        let Ok(expected) = expected_format(uri.unwrap_or(""), kind == "Image") else {
            return Ok(result.unavailable(MediaPlaceholder::NonEmbeddable));
        };
        if let Err(reason) = container.admit(expected) {
            return Ok(result.unavailable(reason));
        }
        result.asset = Some(asset);
        Ok(result)
    }
}

fn diagnostic(
    resource: &MediaResource,
    source: &SourceRef,
    diagnostics: &mut Vec<Diagnostic>,
    b: &mut Budget,
) -> Result<()> {
    if let Some(reason) = resource.placeholder {
        let (code, message) = match reason {
            MediaPlaceholder::Missing => (
                "media_missing",
                "No authorized resource matches this reference",
            ),
            MediaPlaceholder::Ambiguous => (
                "media_ambiguous",
                "Multiple authorized resources match this reference",
            ),
            MediaPlaceholder::Budget => ("media_limit", "Resource exceeds the media budget"),
            MediaPlaceholder::NonEmbeddable => (
                "media_nonembeddable",
                "Original format requires a separate conversion",
            ),
            MediaPlaceholder::InvalidData => (
                "media_invalid",
                "Image bytes are missing, malformed or incompatible with the original format",
            ),
            MediaPlaceholder::ExtractionDisabled => (
                "media_extraction_disabled",
                "Embedded binary extraction is disabled",
            ),
        };
        b.charge(256usize.saturating_add(source.part.len()))?;
        diagnostics.push(Diagnostic {
            phase: "media".into(),
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            part: Some(source.part.clone()),
            locator: Some(source.locator),
        });
    }
    Ok(())
}
fn normalized_link(uri: &str) -> String {
    let path = uri.strip_prefix("file:").unwrap_or(uri);
    if path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && path.as_bytes().get(1) == Some(&b':')
    {
        format!("{}/{}", &uri[..uri.len() - path.len()], path)
    } else {
        uri.into()
    }
}

pub(crate) fn is_caption(name: &str, tag: Option<&str>) -> bool {
    name == "Caption" || name == "XMLElement" && tag == Some("XMLTag/caption")
}
fn caption_node(source: &Source, shape: usize) -> Option<usize> {
    source.children[shape]
        .iter()
        .copied()
        .find(|&i| is_caption(source.name(i), source.attr(i, "MarkupTag")))
}

fn empty_graphic_shape(s: &Source, shape: usize) -> bool {
    s.attr(shape, "ContentType") == Some("GraphicType")
        && !s.children[shape].iter().any(|&i| {
            matches!(
                s.name(i),
                "Rectangle"
                    | "Oval"
                    | "Polygon"
                    | "GraphicLine"
                    | "MultiStateObject"
                    | "TextFrame"
                    | "Group"
            ) || s.name(i) == "XMLElement" && s.attr(i, "MarkupTag") != Some("XMLTag/caption")
        })
}
/// Index the original graphic and file identity. Reading/validating image bytes belongs
/// to materialization, after semantic deletion and the choice of output target.
pub(crate) fn editorial_media(
    compound: &CompoundDocument,
    package: &Package,
    resolved: &ResolvedSource,
    selected: &[SafeInteger],
    available: u64,
) -> Result<Vec<EditorialMedia>> {
    let mut budget = Budget(available);
    budget.charge((package.parts.len() + package.metadata.manifest.len()).saturating_mul(128))?;
    let source = Source::new(compound, package, &mut budget)?;
    let files = Files::new(package);
    let mut candidates = Vec::new();
    for &placement in selected {
        let node = resolved.ordered_nodes[placement.get() as usize].node;
        let graphic = node.get() as usize;
        let is_shape = |i: usize| {
            matches!(
                source.name(i),
                "Rectangle" | "Polygon" | "Oval" | "MultiStateObject" | "GraphicLine"
            )
        };
        let missing_shape = is_shape(graphic)
            && empty_graphic_shape(&source, graphic)
            && !source.children[graphic].iter().any(|&c| {
                matches!(source.name(c), "Image" | "PDF" | "WMF" | "EPS")
                    || child(&source, c, "Link").is_some()
            });
        let shape = if missing_shape {
            node
        } else if let Some(parent) = compound.nodes[graphic]
            .parent
            .filter(|v| is_shape(v.get() as usize))
        {
            parent
        } else {
            continue;
        };
        let link = child(&source, graphic, "Link");
        if !missing_shape
            && !matches!(source.name(graphic), "Image" | "PDF" | "WMF" | "EPS")
            && link.is_none()
        {
            continue;
        }
        let uri = link.and_then(|i| source.attr(i, "LinkResourceURI"));
        let (origin, matched_by, unavailable) = if is_embedded(&source, graphic, link) {
            (Some(MediaOrigin::Embedded(node)), None, None)
        } else if let Some(uri) = uri {
            budget.charge(uri.len().saturating_mul(20))?;
            match files.resolve(uri, compound.source(package, graphic).0) {
                Ok((File::Manifest(e), by)) => {
                    budget.charge(e.resource_id.0.len())?;
                    (
                        Some(MediaOrigin::Manifest(e.resource_id.clone())),
                        Some(by),
                        None,
                    )
                }
                Ok((File::Package(path, _), by)) => (
                    Some(MediaOrigin::Package(copied(path, &mut budget)?)),
                    Some(by),
                    None,
                ),
                Err(reason) => (None, None, Some(reason)),
            }
        } else {
            (None, None, Some(MediaPlaceholder::Missing))
        };
        budget
            .charge(256 + uri.map_or(0, str::len) + source.children[shape.get() as usize].len())?;
        candidates.push(EditorialMedia {
            placement,
            shape_node: shape,
            graphic_node: node,
            caption_node: caption_node(&source, shape.get() as usize).map(safe),
            original_reference: uri.map(str::to_owned),
            origin,
            matched_by,
            unavailable,
        });
    }
    Ok(candidates)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn project(
    s: &Source,
    compound: &CompoundDocument,
    tagged: &TaggedDocument,
    tables: &[CalsTable],
    options: &EffectiveOptions,
    package: &Package,
    (cache, preflight): (&Cache, bool),
    diagnostics: &mut Vec<Diagnostic>,
    b: &mut Budget,
) -> Result<HubMedia> {
    let is_shape = |n: &TaggedNode| {
        n.origin == TagOrigin::Native
            && n.name.as_ref().is_some_and(|q| {
                q.namespace.is_none()
                    && matches!(
                        q.local.as_str(),
                        "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "MultiStateObject"
                    )
            })
    };
    if !tagged.nodes.iter().any(is_shape) && !tables.iter().any(|t| !t.alternative_files.is_empty())
    {
        return Ok(Default::default());
    }
    b.charge(
        package
            .parts
            .len()
            .saturating_add(package.metadata.manifest.len())
            .saturating_mul(192),
    )?;
    let mut p = Projection {
        files: Files::new(package),
        cache,
        preflight,
        remaining_cache_bytes: package.metadata.limits.max_media_cache_bytes.get(),
        selected: BTreeSet::new(),
        needs: BTreeMap::new(),
        assets: BTreeMap::new(),
        embedded: BTreeMap::new(),
        output: HubMedia::default(),
    };
    let decode = options.values.get("process-embedded-images") != Some(&false.into());
    let preserve = options.values.get("preserve-original-image-refs") == Some(&true.into());
    for (ti, node) in tagged.nodes.iter().enumerate().filter(|(_, n)| is_shape(n)) {
        let Some(index) = node.source_node else {
            continue;
        };
        let shape = index.get() as usize;
        b.charge(s.children[shape].len().saturating_mul(16))?;
        let mut graphics: Vec<_> = s.children[shape]
            .iter()
            .copied()
            .filter(|&i| {
                matches!(s.name(i), "Image" | "EPS" | "PDF" | "WMF")
                    || child(s, i, "Link").is_some()
            })
            .collect();
        let caption = caption_node(s, shape);
        if graphics.is_empty() && empty_graphic_shape(s, shape) {
            graphics.push(shape);
        }
        for g in graphics {
            let kind = s.name(g);
            let link = child(s, g, "Link");
            let uri = link.and_then(|i| s.attr(i, "LinkResourceURI"));
            let embedded = is_embedded(s, g, link);
            let name = s.attr(shape, "Self").unwrap_or("");
            let filename =
                label(s, shape, "letex:fileName").or_else(|| label(s, shape, "px:bildFileName"));
            let (part, xml) = compound.source(package, shape);
            b.charge(
                640usize
                    .saturating_add(part.len())
                    .saturating_add(name.len())
                    .saturating_add(uri.map_or(0, str::len))
                    .saturating_add(filename.map_or(0, str::len))
                    .saturating_mul(4),
            )?;
            let source = xml.source_ref(part);
            let base = if embedded {
                match uri {
                    Some(u) => format!(
                        "images/{}",
                        u.strip_prefix("file:")
                            .unwrap_or(u)
                            .rsplit('/')
                            .next()
                            .unwrap()
                    ),
                    None => format!("images/{name}-missing.tif"),
                }
            } else {
                normalized_link(uri.unwrap_or(""))
            };
            let fileref = match filename {
                Some(f) => format!(
                    "{}{f}",
                    base.rsplit_once('/')
                        .map_or("", |(dir, _)| &base[..dir.len() + 1])
                ),
                None => base.clone(),
            };
            let export = child(s, shape, "ObjectExportOption");
            let exported = |key| {
                export
                    .and_then(|i| s.attr(i, key))
                    .filter(|v| *v != "$ID/")
                    .or_else(|| s.attr(g, key))
            };
            let alt = match label(s, shape, "letex:altText") {
                Some(v) => Some(copied(v, b)?),
                None => match exported("CustomAltText").filter(|v| !v.trim().is_empty()) {
                    Some(v) => {
                        b.charge(v.len().saturating_mul(2))?;
                        Some(v.replace("\r\n", " ").replace('\r', " "))
                    }
                    None => None,
                },
            };
            let artifact = exported("ApplyTagType") == Some("TagArtifact");
            let resource = if embedded {
                p.embedded(s, g, uri, &fileref, &source, decode, b)?
            } else if let Some(uri) = uri {
                p.external(uri, kind == "Image", &source, b)?
            } else {
                MediaResource::empty().unavailable(MediaPlaceholder::Missing)
            };
            diagnostic(&resource, &source, diagnostics, b)?;
            let mut variants = vec![];
            if preserve && filename.is_some() {
                variants.push(MediaVariant {
                    condition: if artifact { "web artifact" } else { "web" }.into(),
                    fileref: fileref.clone(),
                });
                if !embedded {
                    variants.push(MediaVariant {
                        condition: "print".into(),
                        fileref: base,
                    });
                }
            }
            let dimensions = dimensions(s, shape, g, tagged.fixed_layout, &source, diagnostics, b)?;
            p.output.placements.push(MediaPlacement {
                source,
                source_node: index,
                tagged_node: safe(ti),
                graphic_kind: kind.into(),
                graphic_node: safe(g),
                caption: caption.map(|c| s.text(c, b)).transpose()?,
                original_reference: uri.map(str::to_owned),
                fileref,
                alt,
                artifact,
                embedded,
                dimensions,
                variants,
                resource,
            });
        }
    }
    for table in tables {
        for (i, alt) in table.alternative_files.iter().enumerate() {
            let fragment = alt
                .fragments
                .first()
                .expect("CALS file has a tagged source");
            let (part, node) = compound.source(package, fragment.source.get() as usize);
            b.charge(
                192usize
                    .saturating_add(part.len())
                    .saturating_add(node.attribute(None, "Self").map_or(0, str::len)),
            )?;
            let source = node.source_ref(part);
            let resource = p.external(&alt.fileref, true, &source, b)?;
            diagnostic(&resource, &source, diagnostics, b)?;
            p.output.table_alternatives.push(TableMediaAlternative {
                tagged_table: table.tagged_node,
                alternative: safe(i),
                resource,
            });
        }
    }
    if !p.needs.is_empty() {
        return Err(EngineError::ResourceRequired(
            p.needs.into_values().collect(),
        ));
    }
    Ok(p.output)
}
