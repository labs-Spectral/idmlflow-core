use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::borrow::Cow;

type ImageRefusal = (MediaPlaceholder, &'static str, &'static str);
type ImageAdmission = std::result::Result<usize, ImageRefusal>;

struct ImageInfo<'a> {
    width: u32,
    height: u32,
    orientation: u32,
    icc: Option<&'a [u8]>,
    psd_composite: Option<PsdComposite>,
    color_transform: Option<ImageColorTransform>,
}

fn inspect_image(
    bytes: &[u8],
    recipe: ImageConversionRecipe,
) -> std::result::Result<ImageInfo<'_>, ImageRefusal> {
    match recipe {
        ImageConversionRecipe::TiffToPngV1 => tiff::inspect(bytes)
            .map(|info| ImageInfo {
                width: info.width,
                height: info.height,
                orientation: info.orientation,
                icc: info.icc,
                psd_composite: None,
                color_transform: info.cmyk.then_some(ImageColorTransform::CmykToSrgbV1),
            })
            .map_err(|reason| (reason.0, reason.1, reason.2)),
        ImageConversionRecipe::PsdToPngV1 => psd::inspect(bytes)
            .map(|info| ImageInfo {
                width: info.width,
                height: info.height,
                orientation: 1,
                icc: info.icc,
                color_transform: (info.mode == PsdCompositeMode::Cmyk)
                    .then_some(ImageColorTransform::CmykToSrgbV1),
                psd_composite: Some(PsdComposite {
                    layer_section_offset: safe(info.layer_section_offset),
                    composite_offset: safe(info.composite_offset),
                    alpha: info.alpha,
                    layer_count: safe(info.layer_count),
                    mode: (info.mode != PsdCompositeMode::Rgb).then_some(info.mode),
                    white_matte: info.white_matte.then_some(true),
                }),
            })
            .map_err(|reason| (reason.0, reason.1, reason.2)),
    }
}

fn media_warning(
    diagnostics: &mut Vec<Diagnostic>,
    source: &SourceRef,
    code: &str,
    message: &str,
    left: &mut u64,
) -> Result<()> {
    reserve_source(left, &source.part, source.native_id.as_deref())?;
    spend(left, 192 + message.len() + code.len())?;
    diagnostics.push(Diagnostic {
        phase: "media".into(),
        severity: Severity::Warning,
        code: code.into(),
        message: message.into(),
        part: Some(source.part.clone()),
        locator: Some(source.locator),
    });
    Ok(())
}

#[derive(Default)]
pub(super) struct Images<'a> {
    pub requests: Vec<ImageConversionRequest>,
    pub bindings: Vec<(usize, usize)>,
    pub diagnostics: Vec<Diagnostic>,
    known: BTreeMap<&'a MediaOrigin, ImageAdmission>,
}
impl<'a> Images<'a> {
    fn inspect(
        &mut self,
        origin: &'a MediaOrigin,
        source: &SourceRef,
        bytes: &[u8],
        recipe: ImageConversionRecipe,
        include_data: bool,
        left: &mut u64,
    ) -> Result<ImageAdmission> {
        let outcome = match inspect_image(bytes, recipe) {
            Ok(info) => {
                let index = self.requests.len();
                let source_data = if matches!(origin, MediaOrigin::Manifest(_)) {
                    None
                } else {
                    spend(
                        left,
                        base64::encoded_len(bytes.len(), true)
                            .expect("bounded image conversion input"),
                    )?;
                    include_data.then(|| STANDARD.encode(bytes))
                };
                reserve_source(left, &source.part, source.native_id.as_deref())?;
                let origin_len = match origin {
                    MediaOrigin::Manifest(id) => id.0.len(),
                    MediaOrigin::Package(path) => path.len(),
                    MediaOrigin::Embedded(_) => 0,
                };
                spend(left, origin_len + 512)?;
                self.requests.push(ImageConversionRequest {
                    index: safe(index),
                    source: source.clone(),
                    origin: origin.clone(),
                    source_media_type: match recipe {
                        ImageConversionRecipe::TiffToPngV1 => "image/tiff",
                        ImageConversionRecipe::PsdToPngV1 => "image/vnd.adobe.photoshop",
                    }
                    .into(),
                    source_sha256: digest(bytes),
                    source_byte_length: safe(bytes.len()),
                    width: safe(info.width as usize),
                    height: safe(info.height as usize),
                    orientation: safe(info.orientation as usize),
                    icc_sha256: info.icc.map(digest),
                    icc_byte_length: info.icc.map(|icc| safe(icc.len())),
                    color_transform: info.color_transform,
                    recipe,
                    psd_composite: info.psd_composite,
                    source_data,
                });
                Ok(index)
            }
            Err(reason) => {
                media_warning(&mut self.diagnostics, source, reason.1, reason.2, left)?;
                Err(reason)
            }
        };
        self.known.insert(origin, outcome);
        Ok(outcome)
    }

    fn bind(
        &mut self,
        admission: ImageAdmission,
        index: usize,
        resource: &mut ProjectionResource,
        left: &mut u64,
    ) -> Result<()> {
        match admission {
            Ok(image) => {
                spend(left, 32)?;
                self.bindings.push((index, image));
            }
            Err(reason) => resource.placeholder = Some(reason.0),
        }
        Ok(())
    }
}

fn extension(path: &str) -> Option<&str> {
    path.rsplit(['/', '\\'])
        .next()
        .and_then(|leaf| leaf.rsplit_once('.'))
        .filter(|(name, _)| !name.is_empty())
        .map(|(_, ext)| ext)
}

fn tiff_extension(path: &str) -> bool {
    extension(path)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff"))
}

fn psd_extension(path: &str) -> bool {
    extension(path).is_some_and(|ext| ext.eq_ignore_ascii_case("psd"))
}

fn psd_layer_override(s: &Source, graphic: SafeInteger, left: &mut u64) -> Result<bool> {
    let Some(options) = s.child(graphic, "GraphicLayerOption") else {
        return Ok(false);
    };
    // GraphicLayer can contain other GraphicLayer elements for groups.
    let mut stack = vec![options];
    while let Some(parent) = stack.pop() {
        spend(left, 16usize.saturating_mul(s.children[idx(parent)].len()))?;
        for &i in &s.children[idx(parent)] {
            if s.native.name(i) != "GraphicLayer" {
                continue;
            }
            if matches!(
                (
                    s.native.attr(i, "OriginalVisibility"),
                    s.native.attr(i, "CurrentVisibility")
                ),
                (Some("true"), Some("false")) | (Some("false"), Some("true"))
            ) {
                return Ok(true);
            }
            stack.push(i);
        }
    }
    Ok(false)
}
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
// Files::resolve already validated the URI. A shared manifest cannot use its
// chapter-local alias as evidence for an absolute authoring-machine path.
fn full_member_suffix(reference: &str, member: &str) -> bool {
    let Some(decoded) = crate::names::decode_uri(reference) else {
        return false;
    };
    let mut components = decoded
        .strip_prefix("file:")
        .unwrap_or(&decoded)
        .rsplit(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".");
    member
        .rsplit('/')
        .all(|part| components.next() == Some(part))
}

pub(super) fn resources<'a>(
    s: &Source,
    m: &MappedDocument,
    e: &'a EditorialDocument,
    cache: &crate::resources::Cache,
    target: &ProjectionTarget,
    include_image_data: bool,
    math: &mut Vec<MathRequest>,
    left: &mut u64,
) -> Result<(Vec<ProjectionResource>, Images<'a>)> {
    use MediaPlaceholder::*;
    let pkg = s.native.package;
    let mut out = vec![];
    let mut images = Images::default();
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
            derivation: None,
        };
        if target.require_qualified_media_path
            && let Some(MediaOrigin::Manifest(id)) = &v.origin
        {
            let qualified = match v.matched_by {
                Some(MediaMatch::RelativeToPart) => true,
                Some(MediaMatch::Path) => {
                    let reference = v.original_reference.as_deref().unwrap_or_default();
                    spend(left, reference.len())?;
                    let entry = cache
                        .entry(&pkg.metadata.manifest, id)
                        .ok_or_else(|| invalid("Missing manifest identity"))?;
                    full_member_suffix(reference, &entry.relative_path)
                }
                _ => false,
            };
            if !qualified {
                reserve_source(left, &r.source.part, r.source.native_id.as_deref())?;
                spend(left, 256)?;
                images.diagnostics.push(Diagnostic {
                    phase: "media".into(),
                    severity: Severity::Warning,
                    code: "media-unqualified-path".into(),
                    message: "Placement does not identify the full shared media path".into(),
                    part: Some(r.source.part.clone()),
                    locator: Some(r.source.locator),
                });
                r.origin = None;
                r.placeholder = Some(Missing);
                out.push(r);
                continue;
            }
        }
        let kind = s.native.name(v.graphic_node);
        let convert_tiff = kind == "Image"
            && target
                .image_conversion
                .is_some_and(ImageConversionPolicy::tiff);
        let convert_psd = kind == "Image"
            && target
                .image_conversion
                .is_some_and(ImageConversionPolicy::psd);
        if let Some(origin) = &v.origin {
            let psd_reference = match origin {
                MediaOrigin::Package(path) => psd_extension(path),
                MediaOrigin::Manifest(id) => cache
                    .entry(&pkg.metadata.manifest, id)
                    .is_some_and(|entry| psd_extension(&entry.relative_path)),
                MediaOrigin::Embedded(_) => false,
            };
            if convert_psd && psd_reference && psd_layer_override(s, v.graphic_node, left)? {
                media_warning(
                    &mut images.diagnostics,
                    &r.source,
                    "psd_layer_visibility_override",
                    "The saved PSD composite may differ from this InDesign placement because layer visibility was overridden",
                    left,
                )?;
            }
            if (convert_tiff || convert_psd)
                && let Some(&admission) = images.known.get(origin)
            {
                images.bind(admission, out.len(), &mut r, left)?;
                out.push(r);
                continue;
            }
            let mut path = None;
            let bytes: Option<Cow<'_, [u8]>> = match origin {
                MediaOrigin::Manifest(id) => {
                    let entry = cache
                        .entry(&pkg.metadata.manifest, id)
                        .ok_or_else(|| invalid("Missing manifest identity"))?;
                    path = Some(entry.relative_path.as_str());
                    let tiff = convert_tiff && tiff_extension(&entry.relative_path);
                    let psd = convert_psd && psd_reference;
                    authorized.insert(id);
                    if let Some(&reason) = target.unavailable_resources.get(id) {
                        if reason == Budget && (tiff || psd) {
                            let code = if psd {
                                "psd_limit_exceeded"
                            } else {
                                "tiff_budget_exceeded"
                            };
                            media_warning(
                                &mut images.diagnostics,
                                &r.source,
                                code,
                                "The linked image exceeds the host resource read limit",
                                left,
                            )?;
                        }
                        r.placeholder = Some(reason);
                        None
                    } else if !tiff
                        && !psd
                        && let Err(reason) =
                            crate::hub::expected_format(&entry.relative_path, kind == "Image")
                    {
                        r.placeholder = Some(reason);
                        None
                    } else if (tiff && entry.byte_length.get() > tiff::MAX_INPUT as u64)
                        || (psd && entry.byte_length.get() > psd::MAX_INPUT as u64)
                    {
                        let code = if psd {
                            "psd_limit_exceeded"
                        } else {
                            "tiff_budget_exceeded"
                        };
                        media_warning(
                            &mut images.diagnostics,
                            &r.source,
                            code,
                            "The linked image exceeds the source byte limit",
                            left,
                        )?;
                        r.placeholder = Some(Budget);
                        None
                    } else if !charged.contains(id) && entry.byte_length.get() > remaining_cache {
                        if tiff || psd {
                            let code = if psd {
                                "psd_limit_exceeded"
                            } else {
                                "tiff_budget_exceeded"
                            };
                            media_warning(
                                &mut images.diagnostics,
                                &r.source,
                                code,
                                "The linked image exceeds the available IDML media cache budget",
                                left,
                            )?;
                        }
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
                        let looks_tiff = convert_tiff
                            && (v.original_reference.as_deref().is_some_and(tiff_extension)
                                || encoded
                                    .get(..8)
                                    .and_then(|prefix| STANDARD.decode(prefix).ok())
                                    .is_some_and(|prefix| tiff::is_tiff(&prefix)));
                        if looks_tiff
                            && encoded.len() > base64::encoded_len(tiff::MAX_INPUT, true).unwrap()
                        {
                            media_warning(
                                &mut images.diagnostics,
                                &r.source,
                                "tiff_budget_exceeded",
                                "The embedded TIFF exceeds the source byte limit",
                                left,
                            )?;
                            r.placeholder = Some(Budget);
                            None
                        } else {
                            spend(left, encoded.len())?;
                            STANDARD.decode(encoded).ok().map(Cow::Owned)
                        }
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
                let reference = path.or(v.original_reference.as_deref()).unwrap_or("");
                let expected = crate::hub::expected_format(reference, kind == "Image");
                if convert_psd && psd_reference {
                    let admission = images.inspect(
                        origin,
                        &r.source,
                        &bytes,
                        ImageConversionRecipe::PsdToPngV1,
                        include_image_data,
                        left,
                    )?;
                    images.bind(admission, out.len(), &mut r, left)?;
                } else if convert_tiff
                    && (tiff_extension(reference)
                        || ((matches!(expected, Ok(None))
                            || matches!(origin, MediaOrigin::Embedded(_)))
                            && tiff::is_tiff(&bytes)))
                {
                    let admission = images.inspect(
                        origin,
                        &r.source,
                        &bytes,
                        ImageConversionRecipe::TiffToPngV1,
                        include_image_data,
                        left,
                    )?;
                    images.bind(admission, out.len(), &mut r, left)?;
                } else {
                    match expected.and_then(|expected| crate::hub::admit_image(&bytes, expected)) {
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
    Ok((out, images))
}
