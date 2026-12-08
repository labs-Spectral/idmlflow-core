mod support;

use idmlflow_core::*;
use serde_json::json;
use support::{fixture, manifest, test_limits};

fn open(engine: &mut Engine, case: &str) -> DocumentId {
    let mut limits = test_limits();
    limits.max_xml_nodes = 1024.try_into().unwrap();
    limits.max_xml_text_bytes = 16384.try_into().unwrap();
    limits.max_artifact_bytes = 65536.try_into().unwrap();
    engine
        .open(&fixture(case), manifest(case), limits)
        .unwrap()
        .value
}

fn property<'a>(style: &'a StyleDescription, name: &str) -> &'a str {
    style
        .effective_properties
        .iter()
        .find(|p| p.name.local == name && p.name.namespace.is_none())
        .unwrap()
        .value
        .as_str()
}

#[test]
fn keeps_colliding_names_and_rejects_inheritance_cycles() {
    let mut engine = Engine::new();
    let document = open(&mut engine, "source-styles");
    let output = engine.inspect(document, InspectOptions::default()).unwrap();
    let catalog: Vec<_> = output
        .value
        .styles
        .iter()
        .filter(|style| style.hub_slug == "A_B")
        .collect();
    assert_eq!(catalog.len(), 3);
    assert_ne!(catalog[0].key, catalog[1].key);
    assert_ne!(catalog[0].key, catalog[2].key);
    assert_eq!(catalog[0].name, catalog[1].name);
    assert_eq!(catalog[0].group_path, ["Éditions%3A A"]);
    assert_eq!(catalog[0].normalized_group_path, ["Éditions: A"]);
    assert_eq!(catalog[1].group_path, ["Other"]);
    assert_eq!(
        catalog[1].based_on.as_ref().unwrap().reference,
        "ParagraphStyle/homonym"
    );
    assert!(catalog[1].based_on.as_ref().unwrap().resolved.is_none());
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "style_slug_collision")
    );
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "invalid_style_name_character")
    );
    let unicode = output
        .value
        .styles
        .iter()
        .find(|s| s.key.native_id == "ParagraphStyle/unicode")
        .unwrap();
    assert_eq!(unicode.name, "T%C3%A9%00moin");
    assert_eq!(unicode.normalized_name, "Témoin");
    for case in ["style-cycle", "style-alias-cycle"] {
        let document = open(&mut engine, case);
        let cycle = engine
            .inspect(document, InspectOptions::default())
            .unwrap_err();
        assert_eq!(cycle.code(), "style_inheritance_cycle");
        assert_eq!(
            cycle.diagnostic().unwrap().part.as_deref(),
            Some("Resources/Styles.xml")
        );
        assert!(cycle.diagnostic().unwrap().locator.is_some());
    }
}

#[test]
fn inherits_same_category_properties_before_overriding_them_locally() {
    let mut engine = Engine::new();
    let document = open(&mut engine, "source-styles");
    let inspection = engine
        .inspect(document, InspectOptions::default())
        .unwrap()
        .value;
    for (category, native_id, name, expected) in [
        (
            StyleCategory::Paragraph,
            "ParagraphStyle/second",
            "Leading",
            "15",
        ),
        (
            StyleCategory::Paragraph,
            "ParagraphStyle/second",
            "PointSize",
            "11",
        ),
        (
            StyleCategory::Paragraph,
            "ParagraphStyle/second",
            "FillColor",
            "Color/Ink",
        ),
        (
            StyleCategory::Character,
            "CharacterStyle/child",
            "FontStyle",
            "Italic",
        ),
        (
            StyleCategory::Object,
            "ObjectStyle/child",
            "FillColor",
            "Color/Base",
        ),
        (
            StyleCategory::Table,
            "TableStyle/child",
            "TableBorderStrokeWeight",
            "2",
        ),
        (StyleCategory::Cell, "CellStyle/child", "TopInset", "2"),
    ] {
        let key = StyleKey {
            category,
            native_id: native_id.to_string(),
        };
        let style = inspection
            .styles
            .iter()
            .find(|style| style.key == key)
            .unwrap();
        assert_eq!(property(style, name), expected);
        if native_id == "ParagraphStyle/second" {
            assert_eq!(
                style
                    .native_properties
                    .iter()
                    .filter(|p| p.name.local == "Leading")
                    .count(),
                2
            );
            assert!(
                style
                    .effective_properties
                    .iter()
                    .any(|p| p.name.namespace.as_deref() == Some("urn:property")
                        && p.value == "native extension")
            );
            assert_eq!(
                style
                    .based_on
                    .as_ref()
                    .unwrap()
                    .resolved
                    .as_ref()
                    .unwrap()
                    .native_id,
                "ParagraphStyle/first"
            );
        }
    }
    let document = open(&mut engine, "style-ambiguous");
    let inspected = engine.inspect(document, InspectOptions::default()).unwrap();
    let child = inspected
        .value
        .styles
        .iter()
        .find(|s| s.key.native_id == "ParagraphStyle/third")
        .unwrap();
    assert!(child.based_on.as_ref().unwrap().resolved.is_none());
    assert!(
        inspected
            .diagnostics
            .iter()
            .any(|d| d.code == "ambiguous_style_reference" && d.locator.is_some())
    );
}

#[test]
fn inspects_raw_style_usage_and_stable_source_references() {
    let mut engine = Engine::new();
    let document = open(&mut engine, "source-styles");
    let inspected = engine.inspect(document, InspectOptions::default()).unwrap();
    let model = inspected.value;
    assert_eq!(
        model.source_hash,
        engine.package_metadata(document).unwrap().value.source_hash
    );
    let usage = model
        .style_usages
        .iter()
        .find(|u| u.reference == "shared")
        .unwrap();
    assert_eq!(usage.category, StyleCategory::Character);
    assert_eq!(usage.style.as_ref().unwrap().native_id, "shared");
    assert_eq!(usage.source.part, "Stories/Récit.xml");
    assert!(usage.source.native_id.is_none());
    assert!(usage.source.locator.line.get() > 0);
    assert!(model.source_ids.contains(&usage.source));
    let missing = model
        .style_usages
        .iter()
        .find(|u| u.reference == "CharacterStyle/missing")
        .unwrap();
    assert!(missing.style.is_none());
    assert!(
        inspected
            .diagnostics
            .iter()
            .any(|d| d.code == "missing_style_reference"
                && d.locator == Some(missing.source.locator))
    );
    assert!(
        model
            .style_usages
            .iter()
            .any(|u| u.property == "BodyRegionCellStyle"
                && u.style.as_ref().unwrap().native_id == "CellStyle/child")
    );
    assert!(!model.style_usages.iter().any(|u| u.reference == "ignored"));
    assert_eq!(model.links[0].source.native_id.as_deref(), Some("link"));
    assert_eq!(model.links[0].reference, "file:Links/pic.tif");
    let reopened = open(&mut engine, "source-styles");
    assert_eq!(
        serde_json::to_value(model).unwrap(),
        serde_json::to_value(
            engine
                .inspect(reopened, InspectOptions::default())
                .unwrap()
                .value
        )
        .unwrap()
    );
}

#[test]
fn assembles_parts_with_virtual_bases_and_keeps_stage_options_and_scope() {
    let mut engine = Engine::new();
    let document = open(&mut engine, "source-styles");
    let mut options = CompatibilityOptions::default();
    options.overrides.insert("srcpaths".into(), json!(true));
    let compound = engine
        .build_compound(document, options.clone())
        .unwrap()
        .value;
    let sibling = engine
        .build_compound(document, CompatibilityOptions::default())
        .unwrap()
        .value;
    let view = engine.compound_document(compound).unwrap().value;
    assert_eq!(view.options.overrides, options.overrides);
    assert_eq!(view.effective_options.entrypoint, "P002");
    assert_eq!(view.effective_options.values["srcpaths"], true);
    assert_eq!(view.effective_options.values["discard-tagging"], false);
    let bases: Vec<_> = view
        .nodes
        .iter()
        .filter_map(|node| node.xml_base.as_deref())
        .collect();
    assert_eq!(
        bases,
        [
            "idml:/designmap.xml",
            "idml:/Resources/Styles.xml",
            "idml:/Stories/R%C3%A9cit.xml"
        ]
    );
    let story = view
        .nodes
        .iter()
        .find(|n| n.xml_base.as_deref() == Some(bases[2]))
        .unwrap();
    assert_eq!(story.parent.unwrap().get(), 0);
    assert_eq!(view.parts[story.part.get() as usize], "Stories/Récit.xml");
    assert!(view.nodes.iter().any(|n| {
        n.source_path
            .as_deref()
            .is_some_and(|p| p.ends_with("/ParagraphStyleRange[1]/CharacterStyleRange[3]"))
    }));
    assert!(
        engine
            .compound_document(sibling)
            .unwrap()
            .value
            .nodes
            .iter()
            .all(|n| n.source_path.is_none())
    );
    let arena = engine.xml_part(document, "designmap.xml").unwrap().value;
    let foreign = arena
        .nodes
        .iter()
        .find(|n| n.element_name().is_some_and(|name| name.local == "Foreign"))
        .unwrap();
    assert!(
        foreign
            .namespace_declarations
            .iter()
            .any(|ns| ns.prefix == "kept" && ns.uri == "urn:kept")
    );
    assert!(
        engine
            .source_part(document, "designmap.xml")
            .unwrap()
            .value
            .windows(25)
            .any(|w| w == b"Stories/R%C3%A9cit.xml\"/>")
    );
    engine.release_stage(StageRef::Compound(compound)).unwrap();
    assert_eq!(
        engine.compound_document(compound).unwrap_err().code(),
        "invalid_handle"
    );
    assert!(engine.compound_document(sibling).is_ok());
    assert_eq!(
        engine.source_bytes(document).unwrap().value,
        fixture("source-styles")
    );
    engine.release(document).unwrap();
    assert_eq!(
        engine.compound_document(sibling).unwrap_err().code(),
        "invalid_handle"
    );
}

#[test]
fn rejects_missing_and_package_escape_refs_without_releasing_source() {
    let mut engine = Engine::new();
    for (case, code) in [
        ("compound-missing", "missing_compound_part"),
        ("compound-escape", "invalid_compound_reference"),
    ] {
        let document = open(&mut engine, case);
        let error = engine
            .build_compound(document, CompatibilityOptions::default())
            .unwrap_err();
        assert_eq!(error.code(), code);
        assert_eq!(
            error.diagnostic().unwrap().part.as_deref(),
            Some("designmap.xml")
        );
        assert!(error.diagnostic().unwrap().locator.is_some());
        assert_eq!(engine.source_bytes(document).unwrap().value, fixture(case));
    }
}

#[path = "styles/xml_comparison.rs"]
mod xml_comparison;

#[test]
fn bounds_group_path_amplification_in_inspection() {
    let mut engine = Engine::new();
    let mut limits = test_limits();
    limits.max_xml_nodes = 1024.try_into().unwrap();
    limits.max_xml_text_bytes = 16384.try_into().unwrap();
    let bytes = fixture("style-wide");
    let document = engine
        .open(&bytes, manifest("style-wide"), limits)
        .unwrap()
        .value;
    let error = engine
        .inspect(document, InspectOptions::default())
        .unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(
        error.diagnostic().unwrap().part.as_deref(),
        Some("Resources/Styles.xml")
    );
    assert_eq!(engine.source_bytes(document).unwrap().value, bytes);
}

#[test]
fn bounds_effective_inheritance_without_truncating_the_catalog() {
    let mut engine = Engine::new();
    let bytes = fixture("style-inherited-wide");
    let document = open(&mut engine, "style-inherited-wide");
    let model = engine
        .inspect(document, InspectOptions::default())
        .unwrap()
        .value;
    assert_eq!(model.styles.len(), 13);
    assert_eq!(property(&model.styles[12], "FillColor").len(), 1800);

    let mut limits = test_limits();
    limits.max_xml_nodes = 1024.try_into().unwrap();
    limits.max_xml_text_bytes = 16384.try_into().unwrap();
    limits.max_artifact_bytes = 28672.try_into().unwrap();
    let tight = engine
        .open(&bytes, manifest("style-inherited-wide"), limits)
        .unwrap()
        .value;
    let error = engine
        .inspect(tight, InspectOptions::default())
        .unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(
        error.diagnostic().unwrap().part.as_deref(),
        Some("Resources/Styles.xml")
    );
    assert_eq!(
        engine.package_metadata(tight).unwrap().value.source_hash,
        model.source_hash
    );
}

#[test]
fn bounds_repeated_inclusion_bases_and_provenance_without_publishing_a_stage() {
    let mut engine = Engine::new();
    for case in ["compound-wide-base", "compound-wide-inclusion"] {
        let bytes = fixture(case);
        let control = open(&mut engine, case);
        let large = engine
            .build_compound(control, CompatibilityOptions::default())
            .unwrap()
            .value;
        let model = engine.compound_document(large).unwrap().value;
        assert_eq!(
            model
                .nodes
                .iter()
                .filter(|node| node.xml_base.is_some())
                .count(),
            64
        );
        assert!(model.nodes.iter().all(|node| node.source_path.is_none()));
        let expected_hash = model.source_hash.clone();

        let mut limits = test_limits();
        limits.max_xml_nodes = 1024.try_into().unwrap();
        limits.max_xml_text_bytes = 16384.try_into().unwrap();
        limits.max_artifact_bytes = 32768.try_into().unwrap();
        let tight = engine.open(&bytes, manifest(case), limits).unwrap().value;
        let error = engine
            .build_compound(tight, CompatibilityOptions::default())
            .unwrap_err();
        assert_eq!(error.code(), "limit_exceeded", "{case}");
        assert_eq!(error.diagnostic().unwrap().phase, "compound", "{case}");
        let mut next_handle = serde_json::to_value(tight).unwrap();
        next_handle["slot"] = json!(1);
        let unpublished: CompoundId = serde_json::from_value(next_handle).unwrap();
        assert_eq!(
            engine.compound_document(unpublished).unwrap_err().code(),
            "invalid_handle"
        );
        assert_eq!(engine.source_bytes(tight).unwrap().value, bytes);
        assert_eq!(
            engine.package_metadata(tight).unwrap().value.source_hash,
            expected_hash
        );
    }
}

#[test]
fn bounds_style_collision_diagnostics_with_a_long_first_id() {
    let mut engine = Engine::new();
    let case = "style-collision-wide";
    let bytes = fixture(case);
    let control = open(&mut engine, case);
    let all = engine.inspect(control, InspectOptions::default()).unwrap();
    assert_eq!(all.value.styles.len(), 34);
    assert_eq!(all.value.styles[0].key.native_id.len(), 1500);
    assert_eq!(
        all.diagnostics
            .iter()
            .filter(|diag| diag.code == "style_slug_collision")
            .count(),
        33
    );

    let mut limits = test_limits();
    limits.max_xml_nodes = 1024.try_into().unwrap();
    limits.max_xml_text_bytes = 16384.try_into().unwrap();
    limits.max_artifact_bytes = 28672.try_into().unwrap();
    let tight = engine.open(&bytes, manifest(case), limits).unwrap().value;
    let error = engine
        .inspect(tight, InspectOptions::default())
        .unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(
        error.diagnostic().unwrap().part.as_deref(),
        Some("Resources/Styles.xml")
    );
    assert_eq!(engine.source_bytes(tight).unwrap().value, bytes);
    assert!(all.diagnostics.iter().all(|diag| diag.message.len() < 512));
}

#[test]
fn uses_the_part_root_base_for_source_paths_under_descendant_xml_base() {
    let mut engine = Engine::new();
    let document = open(&mut engine, "compound-descendant-base");
    let mut options = CompatibilityOptions::default();
    options.overrides.insert("srcpaths".into(), json!(true));
    let compound = engine.build_compound(document, options).unwrap().value;
    let model = engine.compound_document(compound).unwrap().value;
    let expected =
        "idml:/Stories/R%C3%A9cit.xml?xpath=/pkg:Story[1]/Story[1]/ParagraphStyleRange[1]";
    let actual = model.nodes.iter().find_map(|node| {
        node.source_path
            .as_deref()
            .filter(|path| path.ends_with("/Story[1]/ParagraphStyleRange[1]"))
    });
    assert_eq!(actual, Some(expected));
    assert!(
        model
            .parts
            .iter()
            .any(|part| part == "Stories/sub/Nested.xml")
    );
}

#[test]
fn keeps_p007_srcpaths_requested_and_inactive() {
    let mut engine = Engine::new();
    let document = open(&mut engine, "source-styles");
    let mut options = CompatibilityOptions {
        entrypoint: "P007".into(),
        ..CompatibilityOptions::default()
    };
    options.overrides.insert("srcpaths".into(), json!(true));
    let stage = engine.build_compound(document, options).unwrap().value;
    let model = engine.compound_document(stage).unwrap().value;
    assert_eq!(model.options.overrides["srcpaths"], true);
    assert_eq!(model.effective_options.entrypoint, "P007");
    assert_eq!(model.effective_options.values["srcpaths"], true);
    assert!(model.nodes.iter().all(|node| node.source_path.is_none()));
}
