mod support;
use idmlflow_core::*;
use serde_json::json;

fn limits(cache: u64) -> Limits {
    let mut limits = support::test_limits();
    limits.max_package_bytes = 2_000_000.try_into().unwrap();
    limits.max_expanded_bytes = 8_000_000.try_into().unwrap();
    limits.max_part_bytes = 4_000_000.try_into().unwrap();
    limits.max_entries = 500.try_into().unwrap();
    limits.max_xml_depth = 128.try_into().unwrap();
    limits.max_xml_nodes = 200_000.try_into().unwrap();
    limits.max_xml_text_bytes = 4_000_000.try_into().unwrap();
    limits.max_artifact_bytes = 80_000_000.try_into().unwrap();
    limits.max_media_cache_bytes = cache.try_into().unwrap();
    limits
}

fn entry(id: &str, path: &str, bytes: &[u8]) -> ResourceEntry {
    use sha2::{Digest, Sha256};
    serde_json::from_value(
        json!({"resourceId":id,"relativePath":path,"byteLength":bytes.len(),
        "sha256":format!("{:x}", Sha256::digest(bytes))}),
    )
    .unwrap()
}
fn profile() -> CompatibilityOptions {
    CompatibilityOptions {
        entrypoint: "P001".into(),
        ..Default::default()
    }
}
fn stages(e: &mut Engine, d: DocumentId, opts: &CompatibilityOptions) -> TaggedId {
    let c = e.build_compound(d, opts.clone()).unwrap().value;
    let s = e.build_sorted(c, opts.clone()).unwrap().value;
    e.to_tagged(s, opts.clone()).unwrap().value
}
fn opts() -> CompatibilityOptions {
    CompatibilityOptions {
        overrides: [("output-items-not-on-workspace".into(), true.into())].into(),
        ..profile()
    }
}
fn png() -> Vec<u8> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=").unwrap()
}
fn gif() -> Vec<u8> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    STANDARD
        .decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
        .unwrap()
}
fn manifest() -> ResourceManifest {
    let mut entries = support::manifest("media");
    entries.extend([
        entry("photo", "Links/a/photo.png", &png()),
        entry("second", "Links/b/photo.png", &png()),
        entry("unique", "Elsewhere/unique.gif", &gif()),
        entry("original", "Links/scan.tif", b"II*\0"),
    ]);
    entries
}
fn request(e: &Engine, t: TaggedId, o: &CompatibilityOptions) -> Vec<ResourceNeed> {
    e.resource_requirements(
        StageRef::Tagged(t),
        OperationSpec::ProjectHubProperties { options: o.clone() },
    )
    .unwrap()
    .value
}
#[test]
fn late_resource_need_is_retryable_without_publishing() {
    let mut e = Engine::new();
    let opts = opts();
    let bytes = support::fixture("media");
    let d = e.open(&bytes, manifest(), limits(128)).unwrap().value;
    let original_hash = e.inspect(d, Default::default()).unwrap().value.source_hash;
    let t = stages(&mut e, d, &opts);
    let expected = request(&e, t, &opts);
    assert_eq!(
        serde_json::to_value(&expected).unwrap(),
        json!([
        {"resourceId":"photo","purpose":"image","maxBytes":68},
        {"resourceId":"unique","purpose":"image","maxBytes":34}])
    );
    e.supply_resource(d, supply(d, "photo", &png())).unwrap();
    e.supply_resource(d, supply(d, "unique", &gif())).unwrap();
    assert!(request(&e, t, &opts).is_empty());
    e.evict_resources(d, vec![ResourceId("photo".into())])
        .unwrap();
    let snapshot = serde_json::to_value(e.tagged_document(t).unwrap().value).unwrap();
    let error = e
        .project_hub_properties(t, &opts)
        .expect_err("an unsupplied authorized image must suspend the draft");
    assert_eq!(error.code(), "resource_required");
    assert_eq!(
        serde_json::to_value(&error).unwrap(),
        json!({"code":"resource_required","needs":[expected[0]]})
    );
    assert!(matches!(&error, EngineError::ResourceRequired(needs) if needs == &expected[..1]));
    let inspection_after = e.inspect(d, Default::default()).unwrap().value;
    assert_eq!(inspection_after.source_hash, original_hash);
    assert_eq!(
        snapshot,
        serde_json::to_value(e.tagged_document(t).unwrap().value).unwrap()
    );
    e.supply_resource(d, supply(d, "photo", &png())).unwrap();
    let mut replay = serde_json::to_value(e.project_hub_properties(t, &opts).unwrap()).unwrap();
    let copy = e.open(&bytes, manifest(), limits(128)).unwrap().value;
    e.supply_resource(copy, supply(copy, "unique", &gif()))
        .unwrap();
    e.supply_resource(copy, supply(copy, "photo", &png()))
        .unwrap();
    let other = stages(&mut e, copy, &opts);
    let mut initial =
        serde_json::to_value(e.project_hub_properties(other, &opts).unwrap()).unwrap();
    // Only the owning handle changes between independently opened documents.
    for output in [&mut replay, &mut initial] {
        output["value"]
            .as_object_mut()
            .unwrap()
            .remove("tagged")
            .unwrap();
    }
    assert_eq!(replay, initial);
    let media = &replay["value"]["media"];
    assert_eq!(media["placements"][0]["resource"]["matchedBy"], "path");
    assert_eq!(media["placements"][0]["resource"]["origin"]["id"], "photo");
    assert_eq!(media["assets"][0]["bytes"], json!(png()));
    assert_eq!(media["assets"][0]["mediaType"], "image/png");
    assert_eq!(
        media["placements"][1]["resource"]["placeholder"],
        "ambiguous"
    );
    assert_eq!(
        media["placements"][2]["resource"]["matchedBy"],
        "uniqueBasename"
    );
    assert_eq!(media["placements"][3]["resource"]["placeholder"], "missing");
    assert_eq!(
        media["placements"][4]["resource"]["placeholder"],
        "nonEmbeddable"
    );
    e.release_stage(StageRef::Tagged(t)).unwrap();
    assert_eq!(
        e.resource_requirements(
            StageRef::Tagged(t),
            OperationSpec::ProjectHubProperties { options: opts }
        )
        .unwrap_err()
        .code(),
        "invalid_handle"
    );
}
#[test]
fn preflight_needs_fit_one_operation_cache_even_when_several_images_fit_individually() {
    let mut e = Engine::new();
    let d = e
        .open(&support::fixture("media"), manifest(), limits(68))
        .unwrap()
        .value;
    let o = opts();
    let t = stages(&mut e, d, &o);
    let needs = request(&e, t, &o);
    assert_eq!(
        needs.len(),
        1,
        "retry cannot complete with a simultaneous working set larger than the cache"
    );
    e.supply_resource(d, supply(d, "photo", &png())).unwrap();
    let result = e.project_hub_properties(t, &o).unwrap();
    assert_eq!(
        result.value.media.placements[2].resource.placeholder,
        Some(MediaPlaceholder::Budget)
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "media_limit" && d.locator.is_some())
    );
}
#[test]
fn keeps_embedded_source_binary_and_placeholders_distinct_from_web_print_variants() {
    let mut e = Engine::new();
    let d = e
        .open(&support::fixture("media-branches"), vec![], limits(8192))
        .unwrap()
        .value;
    let mut o = opts();
    o.overrides
        .insert("preserve-original-image-refs".into(), true.into());
    let t = stages(&mut e, d, &o);
    let media = e.project_hub_properties(t, &o).unwrap().value.media;
    assert_eq!(
        media.embedded.len(),
        3,
        "shared Image URI, WMF and malformed Image, excluding PDF"
    );
    let photo = &media.placements[0];
    assert_eq!(
        photo.original_reference.as_deref(),
        Some("file:/studio/Links/a/photo.png")
    );
    assert_eq!(photo.fileref, "file:/studio/Links/a/renamed.jpg");
    assert_eq!(
        photo
            .variants
            .iter()
            .map(|v| (v.condition.as_str(), v.fileref.as_str()))
            .collect::<Vec<_>>(),
        [
            ("web", "file:/studio/Links/a/renamed.jpg"),
            ("print", "file:/studio/Links/a/photo.png")
        ]
    );
    assert_eq!(photo.alt.as_deref(), Some("Labeled photo"));
    let embedded = &media.placements[5];
    assert_eq!(embedded.fileref, "images/pixel.png");
    assert_eq!(embedded.alt.as_deref(), Some("Native alt"));
    assert_eq!(embedded.dimensions.image_pixels, Some([144., 36.]));
    assert_eq!(
        media.assets[embedded.resource.asset.unwrap().get() as usize].bytes,
        png()
    );
    assert_eq!(embedded.resource.asset, media.placements[6].resource.asset);
    assert!(!media.placements[7].embedded);
    assert_eq!(
        media.assets[media.placements[8].resource.asset.unwrap().get() as usize].bytes,
        png()
    );
    assert_eq!(
        media.placements[9].resource.placeholder,
        Some(MediaPlaceholder::NonEmbeddable)
    );
    let wmf = &media.embedded[1];
    assert_eq!(wmf.content_type, "WMF");
    assert_eq!(
        media.assets[wmf.asset.unwrap().get() as usize].bytes,
        [1, 2, 3]
    );
    assert_eq!(
        media.placements[10].resource.placeholder,
        Some(MediaPlaceholder::InvalidData)
    );
    o.overrides
        .insert("process-embedded-images".into(), false.into());
    let disabled = e.project_hub_properties(t, &o).unwrap().value.media;
    assert_eq!(disabled.embedded.len(), 3);
    assert!(disabled.embedded.iter().all(|a| a.asset.is_none()));
    assert_eq!(disabled.embedded[0].base64, media.embedded[0].base64);
    assert_eq!(
        disabled.placements[5].resource.placeholder,
        Some(MediaPlaceholder::ExtractionDisabled)
    );
}
#[test]
fn rejects_unbounded_manifest_metadata_before_cache_indexing() {
    let mut e = Engine::new();
    let manifest = vec![entry(&"a".repeat(9000), "Links/pic.png", b"image")];
    let error = e
        .open(&support::fixture("basic"), manifest, support::test_limits())
        .unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
}

fn supply(d: DocumentId, id: &str, bytes: &[u8]) -> SuppliedResource {
    SuppliedResource {
        generation: d.resource_generation(),
        resource_id: ResourceId(id.into()),
        byte_length: (bytes.len() as u64).try_into().unwrap(),
        bytes: bytes.to_vec(),
    }
}
#[test]
fn validates_size_hash_authority_generation_and_recovers_cache_budget() {
    let mut e = Engine::new();
    let bytes = support::fixture("basic");
    let manifest = vec![
        entry("a", "Links/a.png", b"123"),
        entry("b", "Links/b.png", b"456"),
    ];
    let d = e.open(&bytes, manifest.clone(), limits(3)).unwrap().value;
    let other = e.open(&bytes, manifest, limits(3)).unwrap().value;
    for candidate in [
        supply(d, "unknown", b"123"),
        supply(d, "a", b"bad"),
        supply(d, "a", b"12"),
        SuppliedResource {
            byte_length: 2.try_into().unwrap(),
            ..supply(d, "a", b"123")
        },
    ] {
        assert_eq!(
            e.supply_resource(d, candidate).unwrap_err().code(),
            "invalid_resource"
        );
    }
    assert_eq!(
        e.supply_resource(d, supply(other, "a", b"123"))
            .unwrap_err()
            .code(),
        "stale_generation"
    );
    e.supply_resource(d, supply(d, "a", b"123")).unwrap();
    e.supply_resource(d, supply(d, "a", b"123")).unwrap();
    let id = |s: &str| ResourceId(s.into());
    assert!(e.evict_resources(d, vec![id("a"), id("unknown")]).is_err());
    assert_eq!(
        e.supply_resource(d, supply(d, "b", b"456"))
            .unwrap_err()
            .code(),
        "limit_exceeded"
    );
    e.evict_resources(d, vec![id("a"), id("a")]).unwrap();
    e.supply_resource(d, supply(d, "b", b"456")).unwrap();
    e.release(d).unwrap();
    assert_eq!(
        e.supply_resource(d, supply(d, "a", b"123"))
            .unwrap_err()
            .code(),
        "invalid_handle"
    );
    e.supply_resource(other, supply(other, "b", b"456"))
        .unwrap();
}

#[test]
fn charges_copied_bytes_to_the_draft_and_preserves_parent_on_overflow() {
    let mut bytes = png();
    bytes.resize(2_000_000, 0);
    let mut lim = limits(2_000_000);
    lim.max_artifact_bytes = 1_000_000.try_into().unwrap();
    let mut e = Engine::new();
    let d = e
        .open(
            &support::fixture("media"),
            vec![entry("photo", "Links/a/photo.png", &bytes)],
            lim,
        )
        .unwrap()
        .value;
    let o = opts();
    let t = stages(&mut e, d, &o);
    e.supply_resource(d, supply(d, "photo", &bytes)).unwrap();
    assert_eq!(
        e.project_hub_properties(t, &o).unwrap_err().code(),
        "limit_exceeded"
    );
    assert!(e.tagged_document(t).is_ok());
}
#[test]
fn resolves_only_nonempty_cals_fileref_fragments_to_real_resource_ids() {
    let mut e = Engine::new();
    let o = opts();
    let d = e
        .open(
            &support::fixture("tables-style-review"),
            vec![entry("second", "Links/second.png", &png())],
            limits(8192),
        )
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    let needs = request(&e, t, &o);
    assert_eq!(
        needs
            .iter()
            .map(|n| n.resource_id.0.as_str())
            .collect::<Vec<_>>(),
        ["second"]
    );
    e.supply_resource(d, supply(d, "second", &png())).unwrap();
    let draft = e.project_hub_properties(t, &o).unwrap().value;
    assert!(draft.tables[0].has_alternative && draft.tables[0].alternative_files.is_empty());
    let mapped = &draft.media.table_alternatives;
    assert_eq!(mapped.len(), 2);
    assert_eq!(mapped[0].tagged_table, draft.tables[1].tagged_node);
    assert_eq!(
        mapped[0].resource.placeholder,
        Some(MediaPlaceholder::Missing)
    );
    assert_eq!(mapped[1].tagged_table, draft.tables[2].tagged_node);
    assert_eq!(mapped[1].alternative.get(), 0);
    assert_eq!(
        draft.media.assets[mapped[1].resource.asset.unwrap().get() as usize].bytes,
        png()
    );
}

#[test]
fn embedded_collisions_keep_different_payloads_and_safe_distinct_artifact_names() {
    let mut e = Engine::new();
    let o = opts();
    let d = e
        .open(&support::fixture("media-collisions"), vec![], limits(8192))
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    let m = e.project_hub_properties(t, &o).unwrap().value.media;
    assert_eq!(
        m.embedded.len(),
        3,
        "a conflicting URI must not silently substitute the first payload"
    );
    let second = &m.placements[6];
    assert!(second.resource.asset.is_none());
    assert_eq!(
        second.resource.placeholder,
        Some(MediaPlaceholder::Ambiguous)
    );
    let bytes = m.embedded[1].asset.unwrap();
    assert_eq!(m.assets[bytes.get() as usize].bytes, b"other");
    let unsafe_label = &m.placements[8];
    assert!(unsafe_label.fileref.contains(".."));
    let names = m
        .assets
        .iter()
        .map(|a| &a.name)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(names.len(), m.assets.len());
    assert!(
        names
            .iter()
            .all(|n| !n.contains("..") && !n.starts_with('/'))
    );
}

#[test]
fn matches_encoded_part_relations_and_windows_paths_without_granting_uri_access() {
    let mut e = Engine::new();
    let o = opts();
    let manifest = vec![
        entry("first", "Links/maps/a b.png", &png()),
        entry("second", "Links/b/a b.png", &png()),
        entry("remote", "Links/unique.gif", &gif()),
        entry("conflict", "Links/pixel.png", &png()),
    ];
    let d = e
        .open(&support::fixture("media-paths"), manifest, limits(128))
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    assert_eq!(
        request(&e, t, &o)
            .iter()
            .map(|n| n.resource_id.0.as_str())
            .collect::<Vec<_>>(),
        ["first"]
    );
    e.supply_resource(d, supply(d, "first", &png())).unwrap();
    let m = e.project_hub_properties(t, &o).unwrap().value.media;
    assert_eq!(
        m.placements[0].resource.asset,
        m.placements[1].resource.asset
    );
    assert!(matches!(
        m.placements[0].resource.matched_by,
        Some(MediaMatch::RelativeToPart)
    ));
    assert_eq!(
        m.placements[1].fileref,
        "file:/C:/publisher/Links/maps/a%20b.png"
    );
    assert_eq!(
        m.placements[2].resource.placeholder,
        Some(MediaPlaceholder::Missing)
    );
    assert_eq!(
        m.placements[3].resource.placeholder,
        Some(MediaPlaceholder::Missing)
    );
    assert_eq!(
        m.placements[4].resource.placeholder,
        Some(MediaPlaceholder::Ambiguous)
    );
}
#[test]
fn first_verified_contents_pin_an_unhashed_manifest_entry_through_eviction() {
    let mut e = Engine::new();
    let mut resource = entry("a", "Links/a.png", b"123");
    resource.sha256 = None;
    let d = e
        .open(&support::fixture("basic"), vec![resource], limits(3))
        .unwrap()
        .value;
    e.supply_resource(d, supply(d, "a", b"123")).unwrap();
    e.evict_resources(d, vec![ResourceId("a".into())]).unwrap();
    assert_eq!(
        e.supply_resource(d, supply(d, "a", b"456"))
            .unwrap_err()
            .code(),
        "invalid_resource"
    );
    e.supply_resource(d, supply(d, "a", b"123")).unwrap();
}

#[test]
fn native_graphic_kind_and_caption_survive_missing_or_mislabeled_media() {
    let mut e = Engine::new();
    let o = opts();
    let d = e
        .open(
            &support::fixture("media-unknown"),
            vec![entry("preview", "Links/preview.png", &png())],
            limits(128),
        )
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    assert!(
        request(&e, t, &o).is_empty(),
        "a PDF or PICT with a PNG filename must not be reported as an embeddable PNG"
    );
    let out = serde_json::to_value(e.project_hub_properties(t, &o).unwrap().value.media).unwrap();
    let placements = out["placements"].as_array().unwrap();
    assert_eq!(placements.len(), 4);
    for (p, kind) in placements.iter().zip(["PDF", "PICT", "Rectangle", "Image"]) {
        assert_eq!(p["graphicKind"], kind);
    }
    assert_eq!(placements[0]["resource"]["placeholder"], "nonEmbeddable");
    assert_eq!(placements[1]["resource"]["placeholder"], "nonEmbeddable");
    assert_eq!(placements[2]["caption"], "Printed caption");
    assert_eq!(placements[2]["resource"]["placeholder"], "missing");
    assert_eq!(placements[3]["source"]["nativeId"], "child");
}

#[test]
fn a_filename_and_magic_bytes_alone_do_not_produce_an_image_asset() {
    let mut e = Engine::new();
    let o = opts();
    let short = b"\x89PNG\r\n\x1a\n";
    let d = e
        .open(
            &support::fixture("media"),
            vec![entry("photo", "Links/a/photo.png", short)],
            limits(128),
        )
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    e.supply_resource(d, supply(d, "photo", short)).unwrap();
    let m = e.project_hub_properties(t, &o).unwrap().value.media;
    assert!(m.placements[0].resource.asset.is_none());
    assert_eq!(
        m.placements[0].resource.placeholder,
        Some(MediaPlaceholder::InvalidData)
    );
}

fn review() -> (Engine, DocumentId, TaggedId, CompatibilityOptions) {
    let mut e = Engine::new();
    let o = opts();
    let manifest = [
        ("win", "Links/maps/photo.png"),
        ("win-other", "Links/else/photo.png"),
        ("root", "bare.png"),
        ("namesake", "Links/bare.png"),
        ("local", "Stories/local.png"),
        ("other-local", "Links/local.png"),
        ("noext", "Links/extensionless"),
    ]
    .map(|(id, path)| entry(id, path, &png()))
    .to_vec();
    let d = e
        .open(&support::fixture("media-review"), manifest, limits(8192))
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    (e, d, t, o)
}
fn supplied_review() -> OperationOutput<HubDraft> {
    let (mut e, d, t, o) = review();
    for id in ["win", "root", "local", "noext"] {
        e.supply_resource(d, supply(d, id, &png())).unwrap();
    }
    e.project_hub_properties(t, &o).unwrap()
}
#[test]
fn review_windows_file_uri_spellings_resolve_the_same_authorized_file() {
    let m = supplied_review().value.media;
    for p in &m.placements[..3] {
        assert!(
            matches!(&p.resource.origin,Some(MediaOrigin::Manifest(id)) if id.0=="win"),
            "{:?}",
            p.original_reference
        );
        assert_eq!(p.resource.asset, m.placements[0].resource.asset);
    }
}
#[test]
fn review_bare_names_require_uniqueness_after_part_relative_resolution() {
    let (e, _, t, o) = review();
    let needs = request(&e, t, &o);
    assert!(!needs.iter().any(|n| n.resource_id.0 == "root"));
    let m = supplied_review().value.media;
    assert_eq!(
        m.placements[3].resource.placeholder,
        Some(MediaPlaceholder::Ambiguous)
    );
    assert!(
        matches!(&m.placements[4].resource.origin,Some(MediaOrigin::Manifest(id)) if id.0=="local")
    );
    assert!(matches!(
        m.placements[4].resource.matched_by,
        Some(MediaMatch::RelativeToPart)
    ));
}
#[test]
fn review_caption_tag_keeps_missing_graphic_and_localized_diagnostic() {
    let out = supplied_review();
    let p = out
        .value
        .media
        .placements
        .iter()
        .find(|p| p.source.native_id.as_deref() == Some("caption-only"))
        .expect("caption-only graphic placement");
    assert_eq!(p.caption.as_deref(), Some("Caption from the author"));
    assert_eq!(p.resource.placeholder, Some(MediaPlaceholder::Missing));
    assert!(out.diagnostics.iter().any(|d| d.code == "media_missing"
        && d.locator == Some(p.source.locator)
        && d.part.as_deref() == Some(&p.source.part)));
}
#[test]
fn review_extensionless_native_images_identify_linked_and_embedded_bytes() {
    let (e, _, t, o) = review();
    assert!(
        request(&e, t, &o)
            .iter()
            .any(|n| n.resource_id.0 == "noext"),
        "linked extensionless native Image needs its bytes"
    );
    let m = supplied_review().value.media;
    for (i, path) in [
        (5, "Links/extensionless"),
        (6, "file:/studio/embedded-noext"),
    ] {
        let p = &m.placements[i];
        assert_eq!(p.original_reference.as_deref(), Some(path));
        let a = &m.assets[p.resource.asset.expect("admitted extensionless PNG").get() as usize];
        assert_eq!(a.media_type, "image/png");
        assert_eq!(a.bytes, png());
    }
}
#[test]
fn review_container_admission_requires_legal_headers_frames_and_chunk_boundaries() {
    let mut e = Engine::new();
    let o = opts();
    let d = e
        .open(&support::fixture("media-formats"), vec![], limits(8192))
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    let m = e.project_hub_properties(t, &o).unwrap().value.media;
    use sha2::{Digest, Sha256};
    let fixtures: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/synthetic/media/formats.json"
    ))
    .unwrap();
    let mut bad = vec![];
    for p in &m.placements {
        let id = p.source.native_id.as_ref().unwrap();
        if let Some(f) = id.strip_prefix("valid-") {
            let a = &m.assets[p.resource.asset.expect(id).get() as usize];
            assert_eq!(a.media_type, format!("image/{f}"));
            assert_eq!(
                format!("{:x}", Sha256::digest(&a.bytes)),
                fixtures[f]["sha256"].as_str().unwrap()
            );
        } else if p.resource.asset.is_some()
            || p.resource.placeholder != Some(MediaPlaceholder::InvalidData)
        {
            bad.push(id);
        }
    }
    assert!(
        bad.is_empty(),
        "impossible image containers reported as recovered: {bad:?}"
    );
    assert_eq!(m.placements.len(), 8);
}

#[test]
fn review_format_declarations_agree_with_their_own_payloads() {
    let mut e = Engine::new();
    let o = opts();
    let d = e
        .open(
            &support::fixture("media-format-boundaries"),
            vec![],
            limits(8192),
        )
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    let m = e.project_hub_properties(t, &o).unwrap().value.media;
    let admitted: Vec<_> = m
        .placements
        .iter()
        .filter(|p| p.resource.asset.is_some())
        .map(|p| p.source.native_id.as_deref().unwrap())
        .collect();
    assert!(
        admitted.is_empty(),
        "invalid format declarations admitted: {admitted:?}"
    );
    assert_eq!(m.placements.len(), 4);
}

fn variants(package: &str) -> (OperationOutput<HubDraft>, serde_json::Value) {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let fixtures: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/synthetic/media/variants.json"
    ))
    .unwrap();
    let mut e = Engine::new();
    let o = opts();
    let mut manifest = vec![];
    for (name, f) in fixtures.as_object().unwrap() {
        let bytes = STANDARD.decode(f["base64"].as_str().unwrap()).unwrap();
        manifest.push(entry(
            name,
            &format!("Links/{name}.{}", f["extension"].as_str().unwrap()),
            &bytes,
        ));
    }
    let d = e
        .open(&support::fixture(package), manifest, limits(8192))
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    for (name, f) in fixtures.as_object().unwrap() {
        e.supply_resource(
            d,
            supply(
                d,
                name,
                &STANDARD.decode(f["base64"].as_str().unwrap()).unwrap(),
            ),
        )
        .unwrap();
    }
    (e.project_hub_properties(t, &o).unwrap(), fixtures)
}
#[test]
fn rereview_valid_webp_keeps_preframe_metadata_and_unknown_chunks() {
    use sha2::{Digest, Sha256};
    let (out, f) = variants("media-variants");
    let m = out.value.media;
    for id in ["extended-still-linked", "extended-still-embedded"] {
        let p = m
            .placements
            .iter()
            .find(|p| p.source.native_id.as_deref() == Some(id))
            .unwrap();
        let a = &m.assets[p
            .resource
            .asset
            .expect("valid WebP with metadata before the frame and trailing extension")
            .get() as usize];
        assert_eq!(a.media_type, "image/webp");
        assert_eq!(
            format!("{:x}", Sha256::digest(&a.bytes)),
            f["extended-still"]["sha256"].as_str().unwrap()
        );
    }
}
#[test]
fn rereview_animation_is_deferred_but_corrupt_containers_are_invalid() {
    use sha2::{Digest, Sha256};
    let (out, f) = variants("media-variants");
    let m = out.value.media;
    for p in &m.placements {
        let id = p.source.native_id.as_deref().unwrap();
        if id.starts_with("extended-still") {
            continue;
        }
        let corrupt = id.starts_with("invalid-");
        let reason = if corrupt {
            MediaPlaceholder::InvalidData
        } else {
            MediaPlaceholder::NonEmbeddable
        };
        assert_eq!(p.resource.placeholder, Some(reason), "{id}");
        assert!(p.resource.asset.is_none(), "{id}");
        let code = if corrupt {
            "media_invalid"
        } else {
            "media_nonembeddable"
        };
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.code == code && d.locator == Some(p.source.locator)),
            "{id} diagnostic"
        );
        if let Some(name) = id.strip_suffix("-embedded") {
            let Some(MediaOrigin::Embedded(i)) = &p.resource.origin else {
                panic!("embedded source identity")
            };
            let source = &m.embedded[i.get() as usize];
            assert_eq!(source.base64, f[name]["base64"].as_str().unwrap());
            let original = &m.assets[source.asset.unwrap().get() as usize];
            assert_eq!(
                original.media_type,
                format!("image/{}", f[name]["extension"].as_str().unwrap())
            );
            assert_eq!(
                format!("{:x}", Sha256::digest(&original.bytes)),
                f[name]["sha256"].as_str().unwrap()
            );
        }
    }
    assert_eq!(m.placements.len(), 11);
}

#[test]
fn apng_allows_first_frame_control_before_animation_control() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (out, fixtures) = variants("media-apng-order");
    let m = out.value.media;
    let expected = fixtures["animated-png-frame-first"]["base64"]
        .as_str()
        .unwrap();
    let [linked, embedded, invalid @ ..] = m.placements.as_slice() else {
        panic!("expected linked and embedded APNG placements");
    };
    assert!(
        matches!(&linked.resource.origin, Some(MediaOrigin::Manifest(id)) if id.0 == "animated-png-frame-first")
    );
    for placement in [linked, embedded] {
        assert_eq!(
            placement.resource.placeholder,
            Some(MediaPlaceholder::NonEmbeddable)
        );
        assert!(placement.resource.asset.is_none());
    }
    let Some(MediaOrigin::Embedded(id)) = embedded.resource.origin else {
        panic!("expected original embedded APNG");
    };
    let source = &m.embedded[id.get() as usize];
    assert_eq!(source.base64, expected);
    let asset = &m.assets[source.asset.unwrap().get() as usize];
    assert_eq!(asset.media_type, "image/png");
    assert_eq!(asset.bytes, STANDARD.decode(expected).unwrap());

    let cases = [
        "missing-actl",
        "late-actl",
        "duplicate-actl",
        "missing-fctl",
        "duplicate-fctl",
    ];
    assert_eq!(invalid.len(), cases.len());
    for (p, case) in invalid.iter().zip(cases) {
        assert_eq!(p.source.native_id.as_deref(), Some(case));
        assert_eq!(
            p.resource.placeholder,
            Some(MediaPlaceholder::InvalidData),
            "{case}"
        );
        assert!(p.resource.asset.is_none(), "{case}");
    }
}

#[test]
fn final_hub_requires_only_selected_resources_and_publishes_matching_media() {
    let bytes = support::fixture("media");
    let mut e = Engine::new();
    let doc = e.open(&bytes, manifest(), limits(128)).unwrap().value;
    let opts = opts();
    let t = stages(&mut e, doc, &opts);
    let op = OperationSpec::ToHub {
        options: opts.clone(),
    };
    let needs = e
        .resource_requirements(StageRef::Tagged(t), op)
        .unwrap()
        .value;
    assert_eq!(needs, request(&e, t, &opts));
    assert_eq!(
        e.to_hub(t, opts.clone()).unwrap_err().code(),
        "resource_required"
    );
    e.supply_resource(doc, supply(doc, "photo", &png()))
        .unwrap();
    e.supply_resource(doc, supply(doc, "unique", &gif()))
        .unwrap();
    let h = e.to_hub(t, opts).unwrap().value;
    let req = ArtifactRequest {
        outputs: vec![ArtifactKind::HubXml, ArtifactKind::Media],
        source_context: Default::default(),
        statistics_instant: None,
    };
    let set = e.artifacts(StageRef::Hub(h), req).unwrap().value;
    let xml = std::str::from_utf8(&set.artifacts[0].bytes).unwrap();
    for (id, bytes) in [("photo", png()), ("unique", gif())] {
        let asset = set.artifacts.iter().find(|a| a.bytes == bytes).unwrap();
        assert!(xml.contains(&format!("fileref=\"{}\"", asset.name)));
        assert!(asset.source.is_some());
        assert!(e.hub_document(h).unwrap().value.draft.media.placements.iter().any(|m|matches!(&m.resource.origin,Some(MediaOrigin::Manifest(resource)) if resource.0==id)));
    }
    assert_eq!(e.source_bytes(doc).unwrap().value, bytes);
}

#[test]
fn assembly_document_uses_local_paths_and_keeps_shared_resources_visible() {
    let mut engine = Engine::new();
    let entries = vec![
        entry("local", "Book/First/Links/a/photo.png", &png()),
        entry("other", "Book/Next/Links/a/photo.png", &png()),
        entry("shared", "Book/Shared/unique.gif", &gif()),
    ];
    let context =
        serde_json::from_value(json!({"documentPath":"Book/First/book.idml", "entries":entries}))
            .unwrap();
    let id = engine
        .open_with_resources(&support::fixture("media"), context, limits(8192))
        .unwrap()
        .value;
    let options = opts();
    let tagged = stages(&mut engine, id, &options);
    let operation: OperationSpec = serde_json::from_value(json!({
        "operation":"projectHubPropertiesWithFontmaps","options":options,"fontmaps":[]
    }))
    .unwrap();
    let needs = engine
        .resource_requirements(StageRef::Tagged(tagged), operation)
        .unwrap()
        .value;
    assert_eq!(
        needs
            .iter()
            .map(|n| n.resource_id.0.as_str())
            .collect::<Vec<_>>(),
        ["local", "shared"]
    );
}

#[test]
fn review_retains_each_conflicting_embedded_payload_once_and_locates_reversed_geometry() {
    let mut e = Engine::new();
    let o = opts();
    let d = e
        .open(
            &support::fixture("media-geometry-and-identities"),
            vec![],
            limits(8192),
        )
        .unwrap()
        .value;
    let t = stages(&mut e, d, &o);
    let result = e.project_hub_properties(t, &o).unwrap();
    let m = &result.value.media;
    assert_eq!(m.embedded.len(), 2);
    assert_eq!(
        serde_json::to_value(&m.placements[1].resource.origin).unwrap(),
        serde_json::to_value(&m.placements[2].resource.origin).unwrap()
    );
    for p in &m.placements[1..] {
        assert_eq!(p.resource.placeholder, Some(MediaPlaceholder::Ambiguous));
    }
    assert_eq!(m.placements[0].dimensions.shape_points.unwrap()[0], 0.0);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "reversed_rectangle_geometry"
                && d.locator == Some(m.placements[0].source.locator)
                && d.part.as_deref() == Some(m.placements[0].source.part.as_str()))
    );
}
