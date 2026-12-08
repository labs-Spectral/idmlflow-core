mod support;
use idmlflow_core::*;
use serde_json::json;
use std::collections::BTreeMap;
use support::{fixture, manifest, test_limits};

#[test]
fn checks_actual_expansion_and_stale_handles() {
    let mut engine = Engine::new();
    let mut bytes = fixture("basic");
    let doc = engine
        .open(&bytes, manifest("basic"), test_limits())
        .unwrap()
        .value;
    let before = engine.package_metadata(doc).unwrap().value.clone();
    bytes.fill(0);
    let actual_hash = |engine: &Engine| {
        use sha2::{Digest, Sha256};
        format!(
            "{:x}",
            Sha256::digest(engine.source_bytes(doc).unwrap().value)
        )
    };
    assert_eq!(actual_hash(&engine), before.source_hash);
    let other = fixture("actual-expansion");
    let mut limits = test_limits();
    limits.max_expanded_bytes = 95.try_into().unwrap();
    let error = engine.open(&other, manifest("basic"), limits).unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(engine.package_metadata(doc).unwrap().value, &before);
    assert_eq!(actual_hash(&engine), before.source_hash);
    assert_eq!(
        engine.source_part(doc, "Stories/Story.xml").unwrap().value,
        include_bytes!("../../../../tests/fixtures/synthetic/package/Stories/Story.xml")
    );
    assert_eq!(engine.release(doc).unwrap().versions.schema_version, 1);
    let error = engine.package_metadata(doc).unwrap_err();
    assert_eq!(error.code(), "invalid_handle");
    assert_eq!(engine.release(doc).unwrap_err().code(), "invalid_handle");
}

#[test]
fn rejects_string_booleans_and_keeps_entrypoint_defaults() {
    let options = |profile, values| EffectiveOptions::resolve(profile, values);
    for (profile, expected) in [("P001", true), ("P002", false)] {
        let defaults = options(profile, BTreeMap::new()).unwrap().value;
        assert_eq!(defaults.values["discard-tagging"], expected);
        assert!(!defaults.values.contains_key("debug-dir-uri"));
    }
    let overrides = |name: &str, value| BTreeMap::from([(name.to_owned(), value)]);
    assert!(options("python", overrides("typography", json!("False"))).is_err());
    assert_eq!(
        options("python", overrides("typography", json!(false)))
            .unwrap()
            .value
            .values["typography"],
        false
    );
    assert!(options("P001", overrides("debug-dir-uri", json!("/tmp"))).is_err());
    assert_eq!(
        options("P006", BTreeMap::new()).unwrap_err().code(),
        "invalid_options"
    );
    assert_eq!(
        options("P006", overrides("sources", json!("yes+wmf")))
            .unwrap()
            .value
            .values["sources"],
        "yes+wmf"
    );
}

#[test]
fn accepts_only_integral_safe_counters_and_positive_limits() {
    let mut limits = serde_json::to_value(test_limits()).unwrap();
    for invalid in [
        json!(9007199254740992_u64),
        json!(0),
        json!(-1),
        json!(2.1),
        json!("1"),
    ] {
        limits["maxExpandedBytes"] = invalid;
        assert!(serde_json::from_value::<Limits>(limits.clone()).is_err());
    }
    limits.as_object_mut().unwrap().remove("maxExpandedBytes");
    assert!(serde_json::from_value::<Limits>(limits).is_err());
}

#[test]
fn decodes_names_and_preserves_namespace_and_astral_offsets() {
    let mut engine = Engine::new();
    let doc = engine
        .open(&fixture("names"), manifest("names"), test_limits())
        .unwrap()
        .value;
    let metadata = engine.package_metadata(doc).unwrap().value;
    for part in ["Links/café.txt", "Links/été.txt"] {
        assert!(metadata.parts.contains_key(part));
    }
    let nodes = &engine.xml_part(doc, "designmap.xml").unwrap().value.nodes;
    assert!(nodes.iter().any(|n| {
        n.element_name().is_some_and(|name| {
            name.namespace.as_deref()
                == Some("http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging")
                && name.local == "Story"
        })
    }));
    let story = engine.xml_part(doc, "Stories/Story.xml").unwrap();
    let content = story
        .value
        .nodes
        .iter()
        .find(|n| n.element_name().is_some_and(|name| name.local == "Content"))
        .unwrap();
    assert_eq!(
        serde_json::to_value(content.locator).unwrap(),
        json!({"line":1,"column":9,"unit":"unicodeScalar"})
    );
}

#[test]
fn rejects_corrupt_names_sizes_crc_external_xml_and_missing_document() {
    let mut engine = Engine::new();
    for case in [
        "crc",
        "size",
        "invalid-utf8",
        "duplicate",
        "traversal",
        "external",
        "missing-designmap",
        "wrong-root",
        "local-size",
        "file-directory-conflict",
    ] {
        let result = engine.open(&fixture(case), manifest(case), test_limits());
        let error = result.unwrap_err();
        if case == "external" {
            assert_eq!(error.code(), "external_xml_forbidden");
            assert_eq!(
                error.diagnostic().unwrap().part.as_deref(),
                Some("Stories/Story.xml")
            );
        } else {
            assert_eq!(error.code(), "invalid_package", "{case}");
        }
    }
    let first = engine
        .open(&fixture("basic"), manifest("basic"), test_limits())
        .unwrap()
        .value;
    let mut foreign = Engine::new();
    foreign
        .open(&fixture("basic"), manifest("basic"), test_limits())
        .unwrap();
    assert_eq!(foreign.release(first).unwrap_err().code(), "invalid_handle");
    let wrong_kind: StageRef =
        serde_json::from_value(json!({"kind":"compound", "id":first})).unwrap();
    assert_eq!(
        engine.release_stage(wrong_kind).unwrap_err().code(),
        "invalid_handle"
    );
    assert_eq!(
        engine
            .release_stage(StageRef::Document(first))
            .unwrap_err()
            .code(),
        "invalid_handle"
    );
    assert!(engine.package_metadata(first).is_ok());
    let mut forged = serde_json::to_value(first).unwrap();
    forged["slot"] = json!(99);
    assert_eq!(
        engine
            .release(serde_json::from_value(forged).unwrap())
            .unwrap_err()
            .code(),
        "invalid_handle"
    );
}

#[test]
fn enforces_independent_package_entry_and_xml_budgets() {
    for key in [
        "maxPackageBytes",
        "maxEntries",
        "maxPartBytes",
        "maxXmlDepth",
        "maxXmlNodes",
        "maxXmlTextBytes",
    ] {
        let mut limits = serde_json::to_value(test_limits()).unwrap();
        limits[key] = json!(1);
        let error = Engine::new()
            .open(
                &fixture("basic"),
                manifest("basic"),
                serde_json::from_value(limits).unwrap(),
            )
            .unwrap_err();
        assert_eq!(error.code(), "limit_exceeded", "{key}");
    }
}

#[test]
fn accepts_legacy_archives_with_unflagged_utf8_names() {
    let mut engine = Engine::new();
    let doc = engine
        .open(&fixture("unflagged-utf8"), manifest("basic"), test_limits())
        .unwrap()
        .value;
    assert_eq!(
        engine.source_part(doc, "Links/poème.txt").unwrap().value,
        b"utf8"
    );
    let json = serde_json::to_value(engine.package_metadata(doc).unwrap().value).unwrap();
    assert_eq!(
        json["entryOrder"],
        json!(["designmap.xml", "Stories/Story.xml", "Links/poème.txt"])
    );
}

#[test]
fn validates_manifest_paths_identity_and_hash_without_opening_resources() {
    let mut engine = Engine::new();
    let entries = json!([{"resourceId":"r1","relativePath":"Links/épreuve.tif","byteLength":9007199254740991_u64}]);
    let bytes = fixture("basic");
    let doc = engine
        .open(
            &bytes,
            serde_json::from_value(entries.clone()).unwrap(),
            test_limits(),
        )
        .unwrap()
        .value;
    assert_eq!(
        engine.package_metadata(doc).unwrap().value.manifest[0].relative_path,
        "Links/épreuve.tif"
    );
    for (key, value) in [
        ("relativePath", "../escape"),
        ("resourceId", ""),
        ("sha256", "123"),
    ] {
        let mut wrong = entries.clone();
        wrong[0][key] = json!(value);
        assert!(
            engine
                .open(
                    &bytes,
                    serde_json::from_value(wrong).unwrap(),
                    test_limits()
                )
                .is_err()
        );
    }
    let mut duplicates = entries.as_array().unwrap().clone();
    duplicates.push(duplicates[0].clone());
    assert!(
        engine
            .open(
                &bytes,
                serde_json::from_value(json!(duplicates)).unwrap(),
                test_limits()
            )
            .is_err()
    );
}

#[test]
fn validates_streamed_zip_descriptors() {
    let mut engine = Engine::new();
    let doc = engine
        .open(
            &fixture("descriptors"),
            manifest("descriptors"),
            test_limits(),
        )
        .unwrap()
        .value;
    assert_eq!(
        engine.source_part(doc, "designmap.xml").unwrap().value,
        include_bytes!("../../../../tests/fixtures/synthetic/package/designmap.xml")
    );
}

#[test]
fn charges_qualified_attributes_to_xml_node_and_namespace_budgets() {
    let bytes = fixture("namespace-attributes");
    for (key, bound) in [("maxXmlNodes", 3), ("maxXmlTextBytes", 22)] {
        let mut limits = serde_json::to_value(test_limits()).unwrap();
        limits[key] = json!(bound);
        let error = Engine::new()
            .open(&bytes, vec![], serde_json::from_value(limits).unwrap())
            .unwrap_err();
        assert_eq!(error.code(), "limit_exceeded", "{key}");
    }
    // Four attributes (including xmlns) and one element. The ten-byte URI is
    // reserved once for its declaration and once for each of the three names.
    let mut exact = test_limits();
    exact.max_xml_nodes = 5.try_into().unwrap();
    exact.max_xml_text_bytes = 40.try_into().unwrap();
    assert!(Engine::new().open(&bytes, vec![], exact).is_ok());
}

#[test]
fn bounds_qualified_elements_and_restores_shadowed_bindings() {
    let bytes = fixture("namespace-elements");
    let mut tight = test_limits();
    tight.max_xml_text_bytes = 22.try_into().unwrap();
    assert_eq!(
        Engine::new()
            .open(&bytes, vec![], tight)
            .unwrap_err()
            .code(),
        "limit_exceeded"
    );
    let mut engine = Engine::new();
    let id = engine.open(&bytes, vec![], test_limits()).unwrap().value;
    let names: Vec<_> = engine
        .xml_part(id, "designmap.xml")
        .unwrap()
        .value
        .nodes
        .iter()
        .filter_map(|node| node.element_name()?.namespace.as_deref())
        .collect();
    assert_eq!(names, ["urn:source", "urn:other", "urn:source"]);
}

#[test]
fn keeps_namespace_names_in_utf16_and_latin1_parts() {
    for case in ["namespace-utf16", "namespace-latin1"] {
        let mut engine = Engine::new();
        let doc = engine
            .open(&fixture(case), vec![], test_limits())
            .unwrap()
            .value;
        let nodes = &engine.xml_part(doc, "designmap.xml").unwrap().value.nodes;
        assert!(
            nodes
                .iter()
                .filter_map(XmlNode::element_name)
                .any(|name| name.namespace.as_deref() == Some("urn:é")),
            "{case}"
        );
    }
}

#[test]
fn indexes_backslash_directories_without_exposing_a_file() {
    let mut engine = Engine::new();
    let doc = engine
        .open(&fixture("backslash-directory"), vec![], test_limits())
        .unwrap()
        .value;
    assert!(engine.package_metadata(doc).unwrap().value.parts["Stories"].directory);
    assert!(engine.source_part(doc, "Stories").is_err());
    assert!(engine.xml_part(doc, "Stories/Story.xml").is_ok());
}

#[test]
fn rejects_a_backslash_directory_with_payload() {
    let error = Engine::new()
        .open(&fixture("directory-payload"), vec![], test_limits())
        .unwrap_err();
    assert_eq!(error.code(), "invalid_package");
    assert_eq!(error.diagnostic().unwrap().part.as_deref(), Some("Media"));
}

#[test]
fn refuses_two_bindings_for_one_prefix_on_the_same_element() {
    let error = Engine::new()
        .open(&fixture("namespace-duplicate"), vec![], test_limits())
        .unwrap_err();
    assert_eq!(error.code(), "invalid_xml");
}

#[test]
fn review_locates_mismatched_close_after_an_astral_scalar() {
    let error = Engine::new()
        .open(&fixture("xml-lexical-location"), vec![], test_limits())
        .unwrap_err();
    let diagnostic = error.diagnostic().unwrap();
    assert_eq!(diagnostic.part.as_deref(), Some("designmap.xml"));
    let pos = diagnostic.locator.unwrap();
    assert_eq!(
        (pos.line.get(), pos.column.get(), pos.unit),
        (2, 5, OffsetUnit::UnicodeScalar)
    );
}
