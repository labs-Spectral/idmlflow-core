use super::{number, tagged};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use idmlflow_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

const ASSET: &str = "9d4d47d8cce4317c8dd2c05a57d896d71d99af454ac5d2ab51b43058cee417ae";
const ROOT: &str = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging";

#[derive(Default)]
struct TiffOptions<'a> {
    big_endian: bool,
    exif_kind: Option<u16>,
    multipage: bool,
    width: Option<u32>,
    orientation: Option<u16>,
    depth: Option<u16>,
    color: Option<u16>,
    sample_format: Option<u16>,
    icc: Option<&'a [u8]>,
}

// Independently generated 2x3, one-strip grayscale TIFF. All pixels are 42.
fn tiff(o: TiffOptions<'_>) -> Vec<u8> {
    let short = |v: u16| {
        if o.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let long = |v: u32| {
        if o.big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let count = 11 + u16::from(o.exif_kind.is_some()) + u16::from(o.icc.is_some());
    let pixels = 14 + u32::from(count) * 12;
    let additional = pixels + 6;
    let mut b = if o.big_endian {
        b"MM".to_vec()
    } else {
        b"II".to_vec()
    };
    b.extend(short(42));
    b.extend(long(8));
    b.extend(short(count));
    let fields = [
        (256, 4, o.width.unwrap_or(2)),
        (257, 4, 3),
        (258, 3, u32::from(o.depth.unwrap_or(8))),
        (259, 3, 1),
        (262, 3, u32::from(o.color.unwrap_or(1))),
        (273, 4, pixels),
        (274, 3, u32::from(o.orientation.unwrap_or(1))),
        (277, 3, 1),
        (278, 4, 3),
        (279, 4, 6),
        (339, 3, u32::from(o.sample_format.unwrap_or(1))),
    ];
    for (tag, ty, value) in fields {
        b.extend(short(tag));
        b.extend(short(ty));
        b.extend(long(1));
        if ty == 3 {
            b.extend(short(value as u16));
            b.extend([0, 0]);
        } else {
            b.extend(long(value));
        }
    }
    if let Some(kind) = o.exif_kind {
        b.extend(short(34665));
        b.extend(short(kind));
        b.extend(long(1));
        b.extend(long(additional));
    }
    if let Some(icc) = o.icc {
        assert!(icc.len() > 4);
        b.extend(short(34675));
        b.extend(short(7));
        b.extend(long(icc.len() as u32));
        b.extend(long(additional + if o.exif_kind.is_some() { 6 } else { 0 }));
    }
    b.extend(long(if o.multipage { additional } else { 0 }));
    b.extend([42; 6]);
    if o.exif_kind.is_some() || o.multipage {
        b.extend(short(0));
        b.extend(long(0));
    }
    if let Some(icc) = o.icc {
        b.extend(icc);
    }
    b
}

// One uncompressed 16×16 tile containing the requested number of 8-bit planes.
fn tiled_tiff(image_depth: u32, tile_depth: u32) -> Vec<u8> {
    let count = 12u16;
    let pixels = 14 + u32::from(count) * 12;
    let fields = [
        (256u16, 4u16, 16u32),
        (257, 4, 16),
        (258, 3, 8),
        (259, 3, 1),
        (262, 3, 1),
        (277, 3, 1),
        (322, 4, 16),
        (323, 4, 16),
        (324, 4, pixels),
        (325, 4, 16 * 16 * tile_depth),
        (32997, 4, image_depth),
        (32998, 4, tile_depth),
    ];
    let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
    bytes.extend(count.to_le_bytes());
    for (tag, kind, value) in fields {
        bytes.extend(tag.to_le_bytes());
        bytes.extend(kind.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0u32.to_le_bytes());
    for plane in 0..tile_depth {
        bytes.extend(std::iter::repeat_n(42 + plane as u8, 16 * 16));
    }
    bytes
}

fn chunk(b: &mut Vec<u8>, key: &[u8; 4], data: &[u8]) {
    b.extend((data.len() as u32).to_be_bytes());
    let start = b.len();
    b.extend(key);
    b.extend(data);
    b.extend(rawzip::crc32(&b[start..]).to_be_bytes());
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn png(width: u32, height: u32, shade: u8, extra: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    png_with_color(width, height, shade, 0, extra)
}

fn png_with_color(
    width: u32,
    height: u32,
    shade: u8,
    color: u8,
    extra: &[(&[u8; 4], &[u8])],
) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = width.to_be_bytes().to_vec();
    header.extend(height.to_be_bytes());
    header.extend([8, color, 0, 0, 0]);
    chunk(&mut b, b"IHDR", &header);
    for &(key, data) in extra {
        chunk(&mut b, key, data);
    }
    let channels = match color {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => panic!("Unsupported fixture color type"),
    };
    let mut rows = vec![];
    for _ in 0..height {
        rows.push(0);
        rows.extend(std::iter::repeat_n(shade, width as usize * channels));
    }
    chunk(&mut b, b"IDAT", &zlib(&rows));
    chunk(&mut b, b"IEND", &[]);
    b
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn manifest(id: &str, path: &str, bytes: usize) -> Value {
    json!({"resourceId":id,"relativePath":path,"byteLength":bytes,"sha256":null})
}

fn image(identity: &str, reference: &str, embedded: Option<&[u8]>) -> String {
    let stored = embedded.map_or("", |_| " StoredState=\"Embedded\"");
    let contents = embedded.map_or(String::new(), |bytes| {
        format!(
            "<Properties><Contents>{}</Contents></Properties>",
            STANDARD.encode(bytes)
        )
    });
    format!(
        r#"<ParagraphStyleRange AppliedParagraphStyle="P"><CharacterStyleRange><Rectangle Self="shape-{identity}"><ObjectExportOption CustomAltText="alt-{identity}"/><Caption><Content>caption-{identity}</Content></Caption><Image Self="graphic-{identity}">{contents}<Link LinkResourceURI="{reference}"{stored}/></Image></Rectangle><Br/></CharacterStyleRange></ParagraphStyleRange>"#
    )
}

fn build(
    story: &str,
    files: &[(&str, &[u8])],
    manifest: Vec<Value>,
    profile: MappingProfile,
    repeat: bool,
) -> (Engine, DocumentId, MappedId) {
    build_at(story, files, manifest, profile, repeat, None)
}

fn build_at(
    story: &str,
    files: &[(&str, &[u8])],
    manifest: Vec<Value>,
    profile: MappingProfile,
    repeat: bool,
    path: Option<&str>,
) -> (Engine, DocumentId, MappedId) {
    let first =
        r#"<TextFrame Self="f" ParentStory="main" PreviousTextFrame="n" NextTextFrame="n"/>"#;
    let second = if repeat {
        r#"<TextFrame Self="g" ParentStory="main" PreviousTextFrame="n" NextTextFrame="n"/>"#
    } else {
        ""
    };
    let design = format!(
        r#"<Document xmlns:p="{ROOT}"><p:Styles src="Resources/Styles.xml"/><p:Spread><Spread ItemTransform="0 1 -1 0 0 0">{first}{second}</Spread></p:Spread><p:Story src="Stories/Main.xml"/></Document>"#
    );
    let styles = format!(
        r#"<p:Styles xmlns:p="{ROOT}"><RootParagraphStyleGroup><ParagraphStyle Self="P" Name="Body"/></RootParagraphStyleGroup></p:Styles>"#
    );
    let story =
        format!(r#"<p:Story xmlns:p="{ROOT}"><Story Self="main">{story}</Story></p:Story>"#);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("designmap.xml", design.as_bytes()),
        ("Resources/Styles.xml", styles.as_bytes()),
        ("Stories/Main.xml", story.as_bytes()),
    ]
    .into_iter()
    .chain(files.iter().copied())
    {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let mut limits = super::test_limits();
    limits.max_part_bytes = 65536.try_into().unwrap();
    limits.max_expanded_bytes = 262144.try_into().unwrap();
    limits.max_package_bytes = 262144.try_into().unwrap();
    limits.max_xml_nodes = 4096.try_into().unwrap();
    limits.max_xml_text_bytes = 65536.try_into().unwrap();
    limits.max_artifact_bytes = 4_000_000.try_into().unwrap();
    limits.max_media_cache_bytes = (96 * 1024 * 1024).try_into().unwrap();
    let mut engine = Engine::new();
    let doc = if let Some(path) = path {
        engine.open_with_resources(
            &bytes,
            serde_json::from_value(json!({"documentPath":path, "entries":manifest})).unwrap(),
            limits,
        )
    } else {
        engine.open(
            &bytes,
            serde_json::from_value(json!(manifest)).unwrap(),
            limits,
        )
    }
    .unwrap()
    .value;
    let editorial = engine
        .build_editorial(doc, EditorialProfile::default())
        .unwrap()
        .value;
    let profile = if profile.rules.is_empty() {
        serde_json::from_value(json!({"rules":[{"source":{"category":"paragraph","name":"Body"},"target":{"kind":"Para"}}]})).unwrap()
    } else {
        profile
    };
    let mapped = engine.apply_mapping(editorial, profile).unwrap().value;
    (engine, doc, mapped)
}

fn target() -> ProjectionTarget {
    serde_json::from_value(json!({"imageConversion":"tiff-to-png-v1"})).unwrap()
}

fn supply_resource(e: &mut Engine, d: DocumentId, id: &str, bytes: &[u8]) {
    e.supply_resource(
        d,
        SuppliedResource {
            generation: d.resource_generation(),
            resource_id: ResourceId(id.into()),
            byte_length: number(bytes.len() as u64),
            bytes: bytes.to_vec(),
        },
    )
    .unwrap();
}

fn linked(bytes: &[u8]) -> (Engine, DocumentId, MappedId) {
    build(
        &image("link", "../Links/original.TIFF", None),
        &[],
        vec![manifest("source", "Links/original.TIFF", bytes.len())],
        MappingProfile::default(),
        false,
    )
}

fn request(p: &ProjectionPreparation, i: usize) -> Value {
    serde_json::to_value(p).unwrap()["imageRequests"][i].clone()
}

#[test]
fn image_derivatives_preflight_linked_tiff_only_with_adapter() {
    for big_endian in [false, true] {
        let tiff = tiff(TiffOptions {
            big_endian,
            exif_kind: Some(4),
            ..Default::default()
        });
        let (mut e, d, m) = linked(&tiff);
        let legacy = e
            .prepare_pandoc(m, ProjectionTarget::default())
            .unwrap()
            .value;
        let old = serde_json::to_value(&legacy).unwrap();
        assert!(old.get("imageRequests").is_none());
        assert!(old["target"].get("imageConversion").is_none());
        assert!(old["resources"][0].get("derivation").is_none());
        assert_eq!(
            legacy.resources[0].placeholder,
            Some(MediaPlaceholder::NonEmbeddable)
        );
        let preflight = e
            .resource_requirements(
                StageRef::Mapped(m),
                OperationSpec::PreparePandoc { target: target() },
            )
            .unwrap()
            .value;
        assert_eq!(preflight.len(), 1);
        assert_eq!(preflight[0].resource_id.0, "source");
        supply_resource(&mut e, d, "source", &tiff);
        let p = e.prepare_pandoc(m, target()).unwrap().value;
        let r = request(&p, 0);
        assert_eq!(r["origin"], json!({"kind":"manifest","id":"source"}));
        assert_eq!(r["width"], 2);
        assert_eq!(r["height"], 3);
        assert_eq!(r["orientation"], 1);
        assert_eq!(r["sourceMediaType"], "image/tiff");
        assert_eq!(r["sourceSha256"], sha(&tiff));
        assert_eq!(r["sourceByteLength"], tiff.len());
        assert!(r.get("sourceData").is_none());
        assert!(r.get("iccSha256").is_none());
        assert!(p.resources[0].bytes.is_none());
    }
}

#[test]
fn image_derivatives_accept_bounded_classic_exif_ifd_and_long_pointers() {
    for (big_endian, kind) in [(false, 4), (true, 4), (false, 13), (true, 13)] {
        let bytes = tiff(TiffOptions {
            big_endian,
            exif_kind: Some(kind),
            ..Default::default()
        });
        let (mut e, d, m) = linked(&bytes);
        supply_resource(&mut e, d, "source", &bytes);
        let result = e.prepare_pandoc(m, target()).unwrap();
        assert!(
            result.diagnostics.is_empty(),
            "EXIF pointer type {kind}: {:?}",
            result.diagnostics
        );
        assert_eq!(request(&result.value, 0)["sourceSha256"], sha(&bytes));
        assert_eq!(request(&result.value, 0)["width"], 2);
    }

    let mut hostile = tiff(TiffOptions {
        exif_kind: Some(13),
        ..Default::default()
    });
    let pointer = 10 + 11 * 12 + 8;
    hostile[pointer..pointer + 4].copy_from_slice(&(u32::MAX - 1).to_le_bytes());
    let (mut e, d, m) = linked(&hostile);
    supply_resource(&mut e, d, "source", &hostile);
    let result = e.prepare_pandoc(m, target()).unwrap();
    assert_eq!(
        result.value.resources[0].placeholder,
        Some(MediaPlaceholder::InvalidData)
    );
    assert!(result.value.image_requests.is_empty());
}

#[test]
fn image_derivatives_refuse_either_non_unit_tiff_depth() {
    let single_plane = tiled_tiff(1, 1);
    let (mut e, d, m) = linked(&single_plane);
    supply_resource(&mut e, d, "source", &single_plane);
    let accepted = e.prepare_pandoc(m, target()).unwrap();
    assert!(accepted.diagnostics.is_empty());
    assert_eq!(request(&accepted.value, 0)["width"], 16);
    assert_eq!(request(&accepted.value, 0)["height"], 16);

    for (image_depth, tile_depth) in [(2, 2), (2, 1), (1, 2), (0, 1)] {
        let bytes = tiled_tiff(image_depth, tile_depth);
        let (mut e, d, m) = linked(&bytes);
        supply_resource(&mut e, d, "source", &bytes);
        let refused = e.prepare_pandoc(m, target()).unwrap();
        assert!(
            refused.value.image_requests.is_empty(),
            "depths {image_depth}/{tile_depth}"
        );
        assert_eq!(
            refused.value.resources[0].placeholder,
            Some(MediaPlaceholder::NonEmbeddable)
        );
        assert_eq!(refused.diagnostics[0].code, "image_conversion_refused");
        assert!(refused.diagnostics[0].locator.is_some());
    }
}

#[test]
fn image_derivatives_keep_selection_and_authorized_resolution() {
    let tiff = tiff(TiffOptions::default());
    let story = image("ambiguous", "file:///author/amb.tif", None)
        + &image("missing", "file:///author/missing.tif", None)
        + &image("unavailable", "../Links/unavailable.tif", None)
        + &image("budget", "../Links/budget.tif", None);
    let rows = vec![
        manifest("same-a", "A/amb.tif", tiff.len()),
        manifest("same-b", "B/amb.tif", tiff.len()),
        manifest("disabled", "Links/unavailable.tif", tiff.len()),
        manifest("large", "Links/budget.tif", 64 * 1024 * 1024 + 1),
    ];
    let (mut e, _, m) = build(&story, &[], rows, MappingProfile::default(), false);
    let mut opted = target();
    opted.unavailable_resources.insert(
        ResourceId("disabled".into()),
        MediaPlaceholder::ExtractionDisabled,
    );
    let p = e.prepare_pandoc(m, opted).unwrap().value;
    assert!(
        serde_json::to_value(&p)
            .unwrap()
            .get("imageRequests")
            .is_none()
    );
    assert_eq!(
        p.resources
            .iter()
            .map(|r| r.placeholder)
            .collect::<Vec<_>>(),
        [
            Some(MediaPlaceholder::Ambiguous),
            Some(MediaPlaceholder::Missing),
            Some(MediaPlaceholder::ExtractionDisabled),
            Some(MediaPlaceholder::Budget),
        ]
    );
    let profile: MappingProfile = serde_json::from_value(json!({"rules":[{"source":{"category":"paragraph","name":"Body"},"target":{"kind":"Delete"}}]})).unwrap();
    let (mut e, _, m) = build(
        &image("pruned", "../Links/pruned.tif", None),
        &[],
        vec![manifest("pruned", "Links/pruned.tif", tiff.len())],
        profile,
        false,
    );
    let p = e.prepare_pandoc(m, target()).unwrap().value;
    assert!(p.resources.is_empty());
    assert!(
        serde_json::to_value(&p)
            .unwrap()
            .get("imageRequests")
            .is_none()
    );
}

#[test]
fn image_derivatives_refuse_ineligible_tiff_metadata() {
    let mut hostile_count = tiff(TiffOptions::default());
    hostile_count[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
    let mut hostile_offset = tiff(TiffOptions::default());
    hostile_offset[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut hostile_icc = tiff(TiffOptions {
        icc: Some(b"profile"),
        ..Default::default()
    });
    let icc_count = 10 + 11 * 12 + 4;
    hostile_icc[icc_count..icc_count + 4].copy_from_slice(&(4u32 * 1024 * 1024 + 1).to_le_bytes());
    for (bytes, reason, code) in [
        (
            tiff(TiffOptions {
                multipage: true,
                ..Default::default()
            }),
            MediaPlaceholder::NonEmbeddable,
            "image_conversion_refused",
        ),
        (
            tiff(TiffOptions {
                depth: Some(16),
                ..Default::default()
            }),
            MediaPlaceholder::NonEmbeddable,
            "tiff_unsupported_depth",
        ),
        (
            tiff(TiffOptions {
                color: Some(6),
                ..Default::default()
            }),
            MediaPlaceholder::NonEmbeddable,
            "tiff_unsupported_mode",
        ),
        (
            tiff(TiffOptions {
                sample_format: Some(3),
                ..Default::default()
            }),
            MediaPlaceholder::NonEmbeddable,
            "image_conversion_refused",
        ),
        (
            tiff(TiffOptions {
                orientation: Some(9),
                ..Default::default()
            }),
            MediaPlaceholder::InvalidData,
            "image_conversion_refused",
        ),
        (
            tiff(TiffOptions {
                width: Some(0),
                ..Default::default()
            }),
            MediaPlaceholder::InvalidData,
            "image_conversion_refused",
        ),
        (
            tiff(TiffOptions {
                width: Some(100_000_000),
                ..Default::default()
            }),
            MediaPlaceholder::Budget,
            "tiff_budget_exceeded",
        ),
        (
            hostile_count,
            MediaPlaceholder::InvalidData,
            "image_conversion_refused",
        ),
        (
            hostile_offset,
            MediaPlaceholder::InvalidData,
            "image_conversion_refused",
        ),
        (
            hostile_icc,
            MediaPlaceholder::Budget,
            "tiff_budget_exceeded",
        ),
        (
            b"II\x2b\0\x08\0\0\0".to_vec(),
            MediaPlaceholder::NonEmbeddable,
            "image_conversion_refused",
        ),
    ] {
        let (mut e, d, m) = linked(&bytes);
        supply_resource(&mut e, d, "source", &bytes);
        let result = e.prepare_pandoc(m, target()).unwrap();
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, code);
        assert!(result.diagnostics[0].locator.is_some());
        let p = result.value;
        assert!(
            serde_json::to_value(&p)
                .unwrap()
                .get("imageRequests")
                .is_none()
        );
        assert_eq!(p.resources[0].placeholder, Some(reason));
    }
}

#[test]
fn image_derivatives_distinguish_missing_and_bad_profiles_from_tiff_named_inks() {
    for (bytes, reason, code) in [
        (
            include_bytes!("../../../../../tests/fixtures/images/cmyk-unprofiled.tif").as_slice(),
            MediaPlaceholder::NonEmbeddable,
            "tiff_missing_icc_profile",
        ),
        (
            include_bytes!("../../../../../tests/fixtures/images/cmyk-wrong-icc.tif").as_slice(),
            MediaPlaceholder::InvalidData,
            "tiff_invalid_icc_profile",
        ),
        (
            include_bytes!("../../../../../tests/fixtures/images/gray-invalid-icc.tif").as_slice(),
            MediaPlaceholder::InvalidData,
            "tiff_invalid_icc_profile",
        ),
        (
            include_bytes!("../../../../../tests/fixtures/images/named-inks.tif").as_slice(),
            MediaPlaceholder::NonEmbeddable,
            "tiff_named_inks_unsupported",
        ),
    ] {
        let (mut e, d, m) = linked(bytes);
        supply_resource(&mut e, d, "source", bytes);
        let result = e.prepare_pandoc(m, target()).unwrap();
        assert!(result.value.image_requests.is_empty());
        assert_eq!(result.value.resources[0].placeholder, Some(reason));
        assert_eq!(result.diagnostics[0].code, code);
        assert!(result.diagnostics[0].locator.is_some());
    }
}

fn supplement(p: &ProjectionPreparation, i: usize, bytes: &[u8]) -> Value {
    json!({
        "preparation": p.id, "generation": p.generation, "modelHash": p.model_hash, "profileHash": p.profile_hash,
        "index": i, "sourceSha256": request(p, i)["sourceSha256"], "recipe": "tiff-to-png-v1",
        "converter": "imagemagick-wasm", "converterVersion": "0.0.46", "assetSha256": ASSET,
        "outputSha256": sha(bytes), "pngBase64": STANDARD.encode(bytes),
    })
}

fn supply(e: &mut Engine, p: PreparationId, s: &Value) -> EngineResult<ImageDerivativeReceipt> {
    e.supply_image_derivative(p, serde_json::from_value(s.clone()).unwrap())
}

#[test]
fn image_derivatives_overlay_each_occurrence_and_avoid_original_path_collision() {
    let tiff = tiff(TiffOptions::default());
    let png = png(2, 3, 42, &[]);
    let collision = format!("idmlflow-tiff-{}.png", sha(&tiff));
    let story = image("package", "../Links/file.tif", None)
        + &image("embedded", "file:///author/archive.tiff", Some(&tiff))
        + &image("ordinary", &format!("../{collision}"), None)
        + r#"<ParagraphStyleRange AppliedParagraphStyle="P"><CharacterStyleRange><MathToolsML><math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math></MathToolsML></CharacterStyleRange><Br/></ParagraphStyleRange>"#;
    let (mut e, d, m) = build(
        &story,
        &[("Links/file.tif", &tiff), (&collision, &png)],
        vec![],
        MappingProfile::default(),
        true,
    );
    let baseline = e.editorial_stage_bytes(d).unwrap().value;
    let p = e.prepare_pandoc(m, target()).unwrap().value;
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(json["imageRequests"].as_array().unwrap().len(), 2);
    assert_eq!(
        json["imageRequests"][0]["origin"],
        json!({"kind":"package","id":"Links/file.tif"})
    );
    assert_eq!(json["imageRequests"][1]["origin"]["kind"], "embedded");
    for i in 0..2 {
        assert_eq!(request(&p, i)["sourceData"], STANDARD.encode(&tiff));
    }
    assert_eq!(p.resources.len(), 6);
    let math = super::qualified(&p);
    assert_eq!(math.len(), 2);
    assert_eq!(
        e.to_pandoc(p.id, math.clone()).unwrap_err().code(),
        "missing_image_derivative"
    );
    supply(&mut e, p.id, &supplement(&p, 0, &png)).unwrap();
    let partial = e.editorial_stage_bytes(d).unwrap().value;
    assert!(supply(&mut e, p.id, &supplement(&p, 1, b"malformed")).is_err());
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, partial);
    assert!(e.to_pandoc(p.id, math.clone()).is_err());
    supply(&mut e, p.id, &supplement(&p, 1, &png)).unwrap();
    let out = e.to_pandoc(p.id, math).unwrap().value;
    assert_eq!(tagged(&out.ast, "Math").len(), 2);
    let rendered = tagged(&out.ast, "Image");
    assert_eq!(rendered.len(), 6);
    for (position, resource) in out.resources.iter().enumerate() {
        assert_eq!(
            resource.path.as_deref(),
            rendered[position]["c"][2][0].as_str()
        );
        assert_eq!(resource.sha256.as_deref(), Some(sha(&png).as_str()));
        assert_eq!(resource.media_type.as_deref(), Some("image/png"));
        assert_eq!(resource.alternative, p.resources[position].alternative);
        assert_eq!(
            resource.original_reference,
            p.resources[position].original_reference
        );
        assert_eq!(resource.caption_node, p.resources[position].caption_node);
        if position % 3 == 2 {
            assert_eq!(resource.path.as_deref(), Some(collision.as_str()));
            assert!(resource.derivation.is_none());
        } else {
            assert_ne!(resource.path.as_deref(), Some(collision.as_str()));
            assert!(resource.bytes.is_none());
            let receipt = resource.derivation.as_ref().unwrap();
            assert_eq!(receipt.output_byte_length.get(), png.len() as u64);
            assert_eq!(receipt.source_sha256, sha(&tiff));
        }
    }
    assert_eq!(out.resources[0].path, out.resources[3].path);
    assert_eq!(out.resources[1].path, out.resources[4].path);
    assert_eq!(e.source_part(d, "Links/file.tif").unwrap().value, &tiff);
    assert!(
        out.capabilities
            .iter()
            .any(|c| c.construction == "Image" && c.occurrences.get() == 6)
    );
    assert!(
        !out.capabilities
            .iter()
            .any(|c| c.construction == "MediaPlaceholder")
    );
    e.release_stage(StageRef::Preparation(p.id)).unwrap();
    assert_eq!(baseline, e.editorial_stage_bytes(d).unwrap().value);
    assert_eq!(
        supply(&mut e, p.id, &supplement(&p, 0, &png))
            .unwrap_err()
            .code(),
        "invalid_handle"
    );
}

#[test]
fn image_derivatives_reject_stale_and_invalid_supplies_without_changing_stage() {
    let icc = include_bytes!("../../../../../tests/fixtures/images/gray.icc");
    let tiff = tiff(TiffOptions {
        orientation: Some(6),
        icc: Some(icc),
        ..Default::default()
    });
    let (mut e, d, m) = linked(&tiff);
    supply_resource(&mut e, d, "source", &tiff);
    let p = e.prepare_pandoc(m, target()).unwrap().value;
    let foreign = e.prepare_pandoc(m, target()).unwrap().value;
    let baseline = e.editorial_stage_bytes(d).unwrap().value;
    let mut profile = b"Synthetic\0\0".to_vec();
    profile.extend(zlib(icc));
    let good_png = png(3, 2, 42, &[(b"iCCP", &profile)]);
    let good = supplement(&p, 0, &good_png);
    assert_eq!(request(&p, 0)["iccSha256"], sha(icc));
    assert_eq!(request(&p, 0)["iccByteLength"], icc.len());
    assert!(e.to_pandoc(p.id, vec![]).is_err());
    e.evict_resources(d, vec![ResourceId("source".into())])
        .unwrap();
    assert!(supply(&mut e, foreign.id, &good).is_err());
    let (mut other, other_doc, other_map) = linked(&tiff);
    supply_resource(&mut other, other_doc, "source", &tiff);
    let other_prep = other.prepare_pandoc(other_map, target()).unwrap().value;
    assert!(supply(&mut other, other_prep.id, &good).is_err());
    for (key, value) in [
        ("generation", json!(0)),
        ("modelHash", json!("model")),
        ("profileHash", json!("profile")),
        ("index", json!(70)),
        ("index", json!(4_294_967_296u64)),
        ("sourceSha256", json!("source")),
        ("assetSha256", json!("asset")),
        ("converter", json!("unqualified")),
        ("converterVersion", json!("0.0.45")),
        ("outputSha256", json!("output")),
        ("outputSha256", json!("0".repeat(64))),
        ("pngBase64", json!("Zm9=")),
        ("pngBase64", json!("%%%")),
        ("pngBase64", json!("AA")),
    ] {
        let mut bad = good.clone();
        bad[key] = value;
        assert!(
            supply(&mut e, p.id, &bad).is_err(),
            "accepted invalid {key}"
        );
    }
    let mut crc_bad = good_png.clone();
    crc_bad[32] ^= 1;
    let animation_frames = [0, 0, 0, 1, 0, 0, 0, 0];
    let mut frame = [0; 26];
    frame[7] = 3;
    frame[11] = 2;
    let mut trailing = profile.clone();
    trailing.push(0);
    let mut oversized = b"Synthetic\0\0".to_vec();
    oversized.extend(zlib(&[0; 8193]));
    let mut changed = b"Synthetic\0\0".to_vec();
    changed.extend(zlib(b"Different ICC bytes"));
    for bad in [
        crc_bad,
        b"not a PNG".to_vec(),
        png(2, 3, 42, &[(b"iCCP", &profile)]),
        png(3, 2, 42, &[]),
        png(3, 2, 42, &[(b"iCCP", &changed)]),
        png_with_color(3, 2, 42, 2, &[(b"iCCP", &profile)]),
        png(3, 2, 42, &[(b"iCCP", &trailing)]),
        png(3, 2, 42, &[(b"iCCP", &oversized)]),
        png(3, 2, 42, &[(b"iCCP", &profile), (b"iCCP", &profile)]),
        png(3, 2, 42, &[(b"iCCP", &profile), (b"eXIf", b"orientation")]),
        png(
            3,
            2,
            42,
            &[
                (b"acTL", &animation_frames),
                (b"fcTL", &frame),
                (b"iCCP", &profile),
            ],
        ),
        vec![0; 4_000_001],
    ] {
        assert!(supply(&mut e, p.id, &supplement(&p, 0, &bad)).is_err());
    }
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, baseline);
    let receipt = supply(&mut e, p.id, &good).unwrap().value;
    let charged = e.editorial_stage_bytes(d).unwrap().value;
    assert!(charged > baseline);
    assert_eq!(supply(&mut e, p.id, &good).unwrap().value, receipt);
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, charged);
    let different = png(3, 2, 43, &[(b"iCCP", &profile)]);
    assert!(supply(&mut e, p.id, &supplement(&p, 0, &different)).is_err());
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, charged);
    let finalized = e.to_pandoc(p.id, vec![]).unwrap().value;
    assert_eq!(finalized.resources[0].derivation.as_ref(), Some(&receipt));
    assert_eq!(receipt.width.get(), 3);
    assert_eq!(receipt.height.get(), 2);
}

#[test]
fn image_derivatives_require_exactly_representable_tiff_palette_channels() {
    for (bytes, accepted) in [
        (
            include_bytes!("../../../../../tests/fixtures/images/palette-midgrid.tif").as_slice(),
            true,
        ),
        (
            include_bytes!("../../../../../tests/fixtures/images/palette-mixed-precision.tif")
                .as_slice(),
            false,
        ),
    ] {
        let (mut e, d, m) = linked(bytes);
        supply_resource(&mut e, d, "source", bytes);
        let result = e.prepare_pandoc(m, target()).unwrap();
        let request_count = result.value.image_requests.len();
        assert_eq!(request_count, usize::from(accepted));
        if !accepted {
            assert_eq!(
                result.value.resources[0].placeholder,
                Some(MediaPlaceholder::NonEmbeddable)
            );
            assert!(
                result
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "image_conversion_refused")
            );
        }
    }
}

#[test]
fn image_derivatives_require_png_color_compatible_with_source_icc() {
    let tiff = include_bytes!("../../../../../tests/fixtures/images/neutral-rgb-icc.tif");
    let icc = include_bytes!("../../../../../tests/fixtures/images/rgb.icc");
    let (mut e, d, m) = linked(tiff);
    supply_resource(&mut e, d, "source", tiff);
    let p = e.prepare_pandoc(m, target()).unwrap().value;
    assert_eq!(request(&p, 0)["iccSha256"], sha(icc));
    let mut profile = b"Synthetic\0\0".to_vec();
    profile.extend(zlib(icc));
    let rejected = png(3, 2, 42, &[(b"iCCP", &profile)]);
    assert_eq!(
        supply(&mut e, p.id, &supplement(&p, 0, &rejected))
            .unwrap_err()
            .code(),
        "invalid_image_derivative"
    );
    // Truecolor, indexed RGB and truecolor plus alpha can carry the exact RGB profile.
    for (color, extras) in [
        (2, vec![(b"iCCP", profile.as_slice())]),
        (
            3,
            vec![(b"iCCP", profile.as_slice()), (b"PLTE", &[42u8, 42, 42])],
        ),
        (6, vec![(b"iCCP", profile.as_slice())]),
    ] {
        let preparation = e.prepare_pandoc(m, target()).unwrap().value;
        let accepted = png_with_color(3, 2, if color == 3 { 0 } else { 42 }, color, &extras);
        assert!(
            supply(
                &mut e,
                preparation.id,
                &supplement(&preparation, 0, &accepted)
            )
            .is_ok()
        );
    }
}

#[test]
fn scoped_manifest_admits_each_placement_before_resource_requests_and_derivative_reuse() {
    let bytes = tiff(Default::default());
    let entries = vec![manifest("plate", "A/Links/x.tif", bytes.len())];
    let story = image("full", "/author/A/Links/x.tif", None)
        + &image("guess", "/unknown/x.tif", None)
        + &image("alias", "/author/B/Links/x.tif", None)
        + &image("relative", "../Links/x.tif", None);
    let (mut e, d, m) = build_at(
        &story,
        &[],
        entries.clone(),
        Default::default(),
        false,
        Some("A/source.idml"),
    );
    let scoped: ProjectionTarget = serde_json::from_value(
        json!({"requireQualifiedMediaPath": true, "imageConversion":"tiff-to-png-v1"}),
    )
    .unwrap();
    let needs = e
        .resource_requirements(
            StageRef::Mapped(m),
            OperationSpec::PreparePandoc {
                target: scoped.clone(),
            },
        )
        .unwrap()
        .value;
    assert_eq!(needs.len(), 1);
    supply_resource(&mut e, d, "plate", &bytes);
    let result = e.prepare_pandoc(m, scoped.clone()).unwrap();
    let prep = result.value;
    assert_eq!(prep.image_requests.len(), 1);
    assert_eq!(
        prep.resources
            .iter()
            .map(|r| r.placeholder)
            .collect::<Vec<_>>(),
        vec![
            None,
            Some(MediaPlaceholder::Missing),
            Some(MediaPlaceholder::Missing),
            None
        ]
    );
    for row in &prep.resources[1..3] {
        assert!(
            row.origin.is_none()
                && row.path.is_none()
                && row.sha256.is_none()
                && row.derivation.is_none()
        );
        assert!(row.original_reference.is_some() && row.matched_by.is_some());
    }
    assert_eq!(
        result
            .diagnostics
            .iter()
            .filter(|d| d.code == "media-unqualified-path")
            .count(),
        2
    );
    let legacy = e.prepare_pandoc(m, target()).unwrap().value;
    assert!(legacy.resources.iter().all(|r| r.placeholder.is_none()));
    for (reference, candidates) in [
        ("/author/B/Links/x.tif", entries.clone()),
        ("/unknown/x.tif", entries.clone()),
        ("/author/A/Links/x.tif", vec![]),
    ] {
        let (mut e, _, m) = build_at(
            &image("isolated", reference, None),
            &[],
            candidates,
            Default::default(),
            false,
            Some("A/source.idml"),
        );
        let needs = e
            .resource_requirements(
                StageRef::Mapped(m),
                OperationSpec::PreparePandoc {
                    target: scoped.clone(),
                },
            )
            .unwrap()
            .value;
        assert!(needs.is_empty());
        let prep = e.prepare_pandoc(m, scoped.clone()).unwrap().value;
        assert!(prep.image_requests.is_empty() && prep.resources[0].placeholder.is_some());
    }
}

#[test]
fn scoped_manifest_skips_filtered_placements_and_preserves_private_package_resources() {
    let scoped = ProjectionTarget {
        require_qualified_media_path: true,
        ..target()
    };
    let delete = serde_json::from_value(json!({"rules":[{"source":{"category":"paragraph","name":"Body"},"target":{"kind":"Delete"}}]})).unwrap();
    let (mut e, _, m) = build_at(
        &image("pruned", "/unknown/x.tif", None),
        &[],
        vec![manifest("candidate", "A/Links/x.tif", 100)],
        delete,
        false,
        Some("A/book.idml"),
    );
    let output = e.prepare_pandoc(m, scoped.clone()).unwrap();
    assert!(output.value.resources.is_empty() && output.diagnostics.is_empty());
    let bytes = tiff(Default::default());
    let (mut e, _, m) = build_at(
        &image("own", "/unknown/x.tif", None),
        &[("Internal/x.tif", &bytes)],
        vec![],
        Default::default(),
        false,
        Some("A/book.idml"),
    );
    let output = e.prepare_pandoc(m, scoped).unwrap();
    assert!(output.diagnostics.is_empty());
    assert!(matches!(
        output.value.resources[0].origin,
        Some(MediaOrigin::Package(_))
    ));
    assert_eq!(output.value.image_requests.len(), 1);
}

#[test]
fn psd_and_tiff_prepare_together_and_only_psd_accepts_a_bound_refusal() {
    let mut psd = b"8BPS".to_vec();
    psd.extend(1u16.to_be_bytes());
    psd.extend([0; 6]);
    psd.extend(3u16.to_be_bytes());
    for dimension in [3u32, 2] {
        psd.extend(dimension.to_be_bytes());
    }
    psd.extend(8u16.to_be_bytes());
    psd.extend(3u16.to_be_bytes());
    psd.extend([0; 14]); // Empty color mode data, resources and layers, then raw compression.
    psd.extend([42; 18]); // Three planar channels of 2 by 3 pixels.
    let tiff = tiff(TiffOptions::default());
    let story = image("linked-psd", "../Links/image.psd", None)
        + &image("linked-tiff", "../Links/image.tif", None);
    let (mut engine, document, mapped) = build(
        &story,
        &[],
        vec![
            manifest("photoshop", "Links/image.psd", psd.len()),
            manifest("tiff", "Links/image.tif", tiff.len()),
        ],
        MappingProfile::default(),
        false,
    );
    supply_resource(&mut engine, document, "photoshop", &psd);
    supply_resource(&mut engine, document, "tiff", &tiff);
    let prepared = engine
        .prepare_pandoc(
            mapped,
            ProjectionTarget {
                image_conversion: Some(ImageConversionPolicy::TiffAndPsdToPngV1),
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let requests = &prepared.image_requests;
    assert_eq!(requests.len(), 2);
    let photoshop = requests
        .iter()
        .find(|request| request.recipe == ImageConversionRecipe::PsdToPngV1)
        .unwrap();
    let tiff = requests
        .iter()
        .find(|request| request.recipe == ImageConversionRecipe::TiffToPngV1)
        .unwrap();
    assert_eq!(photoshop.source_media_type, "image/vnd.adobe.photoshop");
    assert!(!photoshop.psd_composite.as_ref().unwrap().alpha);
    assert!(tiff.psd_composite.is_none());

    let refusal = |request: &ImageConversionRequest, reason| ImageDerivativeRefusal {
        preparation: prepared.id,
        generation: prepared.generation,
        model_hash: prepared.model_hash.clone(),
        profile_hash: prepared.profile_hash.clone(),
        index: request.index,
        source_sha256: request.source_sha256.clone(),
        reason,
    };
    use ImageDerivativeRefusalReason::{Budget, Decode};
    assert_eq!(
        engine
            .refuse_image_derivative(prepared.id, refusal(tiff, Decode))
            .unwrap_err()
            .code(),
        "stale_image_derivative"
    );
    let mut stale = refusal(photoshop, Decode);
    stale.source_sha256 = "0".repeat(64);
    assert_eq!(
        engine
            .refuse_image_derivative(prepared.id, stale)
            .unwrap_err()
            .code(),
        "stale_image_derivative"
    );
    engine
        .refuse_image_derivative(prepared.id, refusal(photoshop, Decode))
        .unwrap();
    engine
        .refuse_image_derivative(prepared.id, refusal(photoshop, Decode))
        .unwrap();
    assert_eq!(
        engine
            .refuse_image_derivative(prepared.id, refusal(photoshop, Budget))
            .unwrap_err()
            .code(),
        "conflicting_image_derivative"
    );
    assert_eq!(
        engine.to_pandoc(prepared.id, vec![]).unwrap_err().code(),
        "missing_image_derivative"
    );
    let derivative = png(2, 3, 42, &[]);
    supply(
        &mut engine,
        prepared.id,
        &supplement(&prepared, tiff.index.get() as usize, &derivative),
    )
    .unwrap();
    let output = engine.to_pandoc(prepared.id, vec![]).unwrap();
    let refused = output
        .value
        .resources
        .iter()
        .find(|resource| {
            resource
                .original_reference
                .as_deref()
                .is_some_and(|path| path.ends_with(".psd"))
        })
        .unwrap();
    assert_eq!(refused.placeholder, Some(MediaPlaceholder::InvalidData));
    assert!(refused.path.is_none());
    assert!(refused.derivation.is_none());
    assert_eq!(tagged(&output.value.ast, "Image").len(), 1);
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "psd_composite_unreadable" && d.locator.is_some())
    );
}
