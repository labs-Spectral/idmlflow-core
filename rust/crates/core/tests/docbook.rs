#[allow(dead_code)]
mod support;
use idmlflow_core::*;
use serde_json::json;

fn stage(case: &str, version: &str) -> (Engine, DocumentId, HubId) {
    limited_stage(case, version, 60_000_000)
}
fn limited_stage(case: &str, version: &str, budget: u64) -> (Engine, DocumentId, HubId) {
    stage_with_limits(case, version, budget, 150000, 8000000)
}
fn stage_with_limits(
    case: &str,
    version: &str,
    budget: u64,
    nodes: u64,
    text_bytes: u64,
) -> (Engine, DocumentId, HubId) {
    let bytes = support::fixture(case);
    let mut engine = Engine::new();
    let limits = serde_json::from_value(json!({
        "maxPackageBytes":2000000,"maxPartBytes":2000000,"maxExpandedBytes":8000000,
        "maxEntries":500,"maxXmlDepth":128,"maxXmlNodes":nodes,"maxXmlTextBytes":text_bytes,
        "maxMediaCacheBytes":2000000,"maxArtifactBytes":budget
    }))
    .unwrap();
    let doc = engine
        .open(&bytes, support::manifest(case), limits)
        .unwrap()
        .value;
    let opts = CompatibilityOptions {
        entrypoint: "P001".into(),
        overrides: [
            ("output-items-not-on-workspace".into(), true.into()),
            ("hub-version".into(), version.into()),
            ("discard-tagging".into(), false.into()),
        ]
        .into(),
    };
    let c = engine.build_compound(doc, opts.clone()).unwrap().value;
    let s = engine.build_sorted(c, opts.clone()).unwrap().value;
    let t = engine.to_tagged(s, opts.clone()).unwrap().value;
    let h = engine.to_hub(t, opts).unwrap().value;
    (engine, doc, h)
}

fn xml(set: &ArtifactSet) -> &str {
    std::str::from_utf8(&set.artifacts[0].bytes).unwrap()
}
#[test]
fn runs_wrapper_stages_in_audited_order() {
    let (mut e, d, h) = stage("docbook-mixed", "1.2");
    let spec: OperationSpec =
        serde_json::from_value(json!({"operation":"toDocBook","options":{}})).unwrap();
    assert!(
        e.resource_requirements(StageRef::Hub(h), spec.clone())
            .unwrap()
            .value
            .is_empty()
    );
    let base = e.to_docbook(h, Default::default()).unwrap().value;
    assert_eq!(base.artifacts[0].kind, ArtifactKind::DocBookXml);
    assert_eq!(base.effective_options.entrypoint, "idmlflow-docbook-v1");
    assert_eq!(
        serde_json::to_value(&base.effective_options.values).unwrap(),
        json!({"typography":false,"thinSpaces":false,"linebreaks":false,"ignoreOverrides":false,"media":"Links","raster":null,"vector":null})
    );
    let doc = xml(&base);
    assert!(doc.contains("version=\"5.0\""));
    assert!(!doc.contains("xml-model") && !doc.contains("<info"));
    let start = doc.find("soft").unwrap();
    assert_eq!(
        &doc[start..start + doc[start..].find("</para>").unwrap()],
        "soft\u{ad}hyphen  : «  test ! »... https://example.org/test rag next"
    );
    assert!(doc.contains(">left <phrase xmlns=\"http://docbook.org/ns/docbook\" role=\"ink\">onetwo</phrase> right</para>"));
    for thin in [false, true] {
        let opts = DocBookOptions {
            typography: true,
            thin_spaces: thin,
            linebreaks: true,
            ..Default::default()
        };
        let set = e.to_docbook(h, opts).unwrap().value;
        assert!(xml(&set).contains(&format!(
            "softhyphen{}: « test ! »… https://example.org/test rag<simpara",
            if thin { ' ' } else { ' ' }
        )));
        assert!(xml(&set).contains("<?asciidoc-br?></simpara>next</para>"));
        assert_eq!(set.effective_options.values["thinSpaces"], thin);
    }
    assert_eq!(
        e.source_bytes(d).unwrap().value,
        support::fixture("docbook-mixed")
    );
    assert!(
        e.to_docbook(h, Default::default()).unwrap().value.artifacts[0].bytes
            == base.artifacts[0].bytes
    );
    e.release_stage(StageRef::Hub(h)).unwrap();
    assert_eq!(
        e.to_docbook(h, Default::default()).unwrap_err().code(),
        "invalid_handle"
    );
    assert_eq!(
        e.resource_requirements(StageRef::Hub(h), spec)
            .unwrap_err()
            .code(),
        "invalid_handle"
    );
}

#[test]
fn keeps_all_endnote_blocks_and_callsite_identities() {
    let (mut e, _, h) = stage("references", "1.2");
    let set = e.to_docbook(h, Default::default()).unwrap().value;
    let s = xml(&set);
    assert!(s.contains("before<anchor xml:id=\"id_endnoteAnchor-callA\"/><footnote endnote=\"1\" xml:id=\"id_en-body\"><para xmlns=\"http://docbook.org/ns/docbook\"><?ACE 4?>first</para><para xmlns=\"http://docbook.org/ns/docbook\">second</para></footnote>between<footnoteref linkend=\"id_en-body\" xml:id=\"id_endnoteAnchor-callB\"/>after"));
    assert_eq!(s.matches(">second</para>").count(), 1);
    assert!(s.contains(
        ">foot one</para><para xmlns=\"http://docbook.org/ns/docbook\">foot two</para></footnote>"
    ));
    assert!(s.contains("id_en-orphan\" role=\"hub:endnote\"/>orphan</article>"));
    assert!(
        set.diagnostics
            .iter()
            .any(|d| d.code == "docbook_orphan_endnote"
                && d.part.as_deref() == Some("Stories/Story.xml")
                && d.locator.is_some())
    );
    assert!(s.contains("xlink:href=\"file:/C:/A%20B/autre.indd#id_DUK_22\""));
    let (mut e, d, h) = stage("reference-errors", "1.2");
    let err = e.to_docbook(h, Default::default()).unwrap_err();
    assert_eq!(err.code(), "unresolved_note");
    assert_eq!(
        err.diagnostic().unwrap().part.as_deref(),
        Some("Stories/Story.xml")
    );
    assert!(err.diagnostic().unwrap().locator.is_some());
    assert!(e.hub_document(h).is_ok());
    assert_eq!(
        e.source_bytes(d).unwrap().value,
        support::fixture("reference-errors")
    );
}
#[test]
fn retains_media_artifacts_and_their_source_identity() {
    let (mut e, _, h) = stage("media-review", "1.2");
    let opts = DocBookOptions {
        raster: Some("jpg".into()),
        media: "Art".into(),
        ..Default::default()
    };
    let set = e.to_docbook(h, opts).unwrap().value;
    let selected = set
        .media_references
        .iter()
        .find(|r| r.image_id.as_deref() == Some("img__embedded-noext"))
        .unwrap();
    assert_eq!(selected.docbook_reference, "Art/0.jpg");
    assert_eq!(
        selected.source.as_ref().unwrap().native_id.as_deref(),
        Some("embedded-noext")
    );
    assert!(matches!(selected.origin, Some(MediaOrigin::Embedded(_))));
    let a = set
        .artifacts
        .iter()
        .find(|a| Some(&a.name) == selected.asset_name.as_ref())
        .unwrap();
    assert_eq!(a.media_type, "image/png");
    assert_eq!(&a.bytes[..8], b"\x89PNG\r\n\x1a\n");
    let missing = set
        .media_references
        .iter()
        .find(|r| r.image_id.as_deref() == Some("img__caption-only"))
        .unwrap();
    assert_eq!(missing.placeholder, Some(MediaPlaceholder::Missing));
    assert!(missing.asset_name.is_none());
    assert!(
        xml(&set).contains(">Caption from the author</alt><imageobject role=\"missing-media\">")
    );
    let cat = build_override_catalog(
        e.hub_document(h).unwrap().value,
        OverridePolicy::HistoricalHeuristics,
    )
    .unwrap();
    let obj = cat
        .overrides
        .iter()
        .find(|r| r.category == OverrideCategory::Object)
        .unwrap();
    assert_eq!(obj.role, "object-override-1");
    assert_eq!(obj.uses.len(), 7);
    assert!(obj.signature.iter().any(|p| p.0 == "width"));
    assert_ne!(obj.uses[0].hub_node, obj.uses[1].hub_node);
    let ignored = e
        .to_docbook(
            h,
            DocBookOptions {
                ignore_overrides: true,
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    assert!(!xml(&ignored).contains("object-override"));
}
#[test]
fn retains_foreign_bindings_and_legacy_body_content() {
    let (mut e, _, h) = stage("hub-annotation", "1.2");
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    let s = xml(&a);
    assert!(s.contains("xmlns:k=\"urn:kind\"") && s.contains("xmlns:a=\"urn:annotation\""));
    assert!(s.contains("xml:space=\"preserve\">  \t  </m:mtext><!--comment--><?source exact?><a:value kind=\"k:term\">  foreign  </a:value>"));
    let cat = build_override_catalog(
        e.hub_document(h).unwrap().value,
        OverridePolicy::AllProperties,
    )
    .unwrap();
    let keys: std::collections::BTreeSet<_> = cat
        .styles
        .iter()
        .filter(|s| s.native_name == "Shared")
        .filter_map(|s| s.key.as_ref().map(|k| k.category))
        .collect();
    assert_eq!(
        keys,
        [StyleCategory::Paragraph, StyleCategory::Character].into()
    );
    for version in ["1.0", "1.2"] {
        let (mut e, _, h) = stage("hub-final", version);
        let a = e.to_docbook(h, Default::default()).unwrap().value;
        assert!(xml(&a).contains("<article") && xml(&a).contains("version=\"5.0\""));
        assert!(xml(&a).contains("<phrase remap=\"numerator\">numerator-content</phrase>"));
    }
}
#[test]
fn literal_text_and_failed_options_preserve_the_hub() {
    let (mut e, _, h) = stage("docbook-literal", "1.2");
    for ty in [false, true] {
        let a = e
            .to_docbook(
                h,
                DocBookOptions {
                    typography: ty,
                    ..Default::default()
                },
            )
            .unwrap()
            .value;
        assert!(xml(&a).contains(r"literal \s+  spaces  kept"));
    }
    let opts = DocBookOptions {
        media: "\u{0001}".into(),
        ..Default::default()
    };
    let (mut media, _, mh) = stage("media-review", "1.2");
    assert!(media.to_docbook(mh, opts).is_err());
    for (key, opts) in [
        (
            "raster",
            DocBookOptions {
                media: "Art".into(),
                raster: Some("image/jpeg".into()),
                ..Default::default()
            },
        ),
        (
            "vector",
            DocBookOptions {
                vector: Some("image/svg+xml".into()),
                ..Default::default()
            },
        ),
    ] {
        let error = media.to_docbook(mh, opts).unwrap_err();
        assert_eq!(error.code(), "invalid_options");
        assert_eq!(error.diagnostic().unwrap().part.as_deref(), Some(key));
    }
    assert!(media.to_docbook(mh, Default::default()).is_ok());
}

#[test]
fn relocates_a_bare_single_block_and_preserves_uncalled_blocks() {
    let (mut e, _, h) = stage("docbook-bare-note", "1.2");
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(
        xml(&a).contains("before<footnote endnote=\"1\"><para>orphan</para></footnote>between")
    );
    assert_eq!(xml(&a).matches(">orphan<").count(), 1);
    let (mut e, _, h) = stage("docbook-orphan-blocks", "1.2");
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(xml(&a).contains("role=\"hub:endnote\"/>orphan</para><para xmlns=\"http://docbook.org/ns/docbook\">orphan second</para>"));
}

#[test]
fn classifies_cssa_with_an_explicit_heuristic_policy() {
    let (mut e, _, h) = stage("docbook-overrides", "1.2");
    let raw = e.hub_document(h).unwrap().value;
    let heuristic = build_override_catalog(raw, OverridePolicy::HistoricalHeuristics).unwrap();
    let all = build_override_catalog(raw, OverridePolicy::AllProperties).unwrap();
    assert_eq!(heuristic.overrides.len(), 2);
    let c = &heuristic.overrides[1];
    assert_eq!(c.category, OverrideCategory::Character);
    assert_eq!(c.signature, vec![("font-size".into(), "11pt".into())]);
    assert_eq!(c.base_roles, ["A".into(), "B".into()].into());
    assert_eq!(c.uses.len(), 2);
    assert_eq!(
        c.uses[0].full_signature[1],
        ("letter-spacing".into(), "0.01em".into())
    );
    assert_eq!(
        c.uses[1].full_signature[1],
        ("letter-spacing".into(), "0.02em".into())
    );
    assert_eq!(all.overrides.len(), 3);
    assert_eq!(all.overrides[2].role, "character-override-2");
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(xml(&a).contains("Body paragraph-override-1"));
    assert!(
        xml(&a).contains("A character-override-1") && xml(&a).contains("B character-override-1")
    );
    assert!(
        xml(&a).contains("role=\"stop converted-tab\"")
            && xml(&a).contains("role=\"converted-tab\">\t</phrase>")
    );
}

#[test]
fn limits_reference_expansion_without_publishing_partial_artifacts() {
    let (mut e, _, h) = limited_stage("media-review", "1.2", 300_000);
    let opts = DocBookOptions {
        media: "m".repeat(50_000),
        ..Default::default()
    };
    assert_eq!(e.to_docbook(h, opts).unwrap_err().code(), "limit_exceeded");
    let next = e.to_docbook(h, Default::default()).unwrap().value;
    assert_eq!(next.media_references.len(), 8);
}
#[test]
fn preserves_authored_lines_and_multibyte_note_ownership() {
    let (mut e, _, h) = stage("docbook-unicode-notes", "1.2");
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(xml(&a).contains("<?ACE 4?>é😀第一</para><para xmlns=\"http://docbook.org/ns/docbook\">第二</para></footnote>"));
    let (mut e, _, h) = stage("docbook-lines", "1.2");
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(xml(&a).contains(">before\n  authored line\nend.</para>"));
}

#[test]
fn keeps_cals_relationships_after_metadata_cleanup() {
    let (mut e, _, h) = stage("tables", "1.2");
    let hub = e.hub_document(h).unwrap().value;
    let mut grid_rules = 0;
    for event in ::xml::reader::ParserConfig::new().create_reader(hub.xml.as_slice()) {
        if let ::xml::reader::XmlEvent::StartElement {
            name, attributes, ..
        } = event.unwrap()
            && name.namespace.as_deref() == Some("http://www.w3.org/1996/css")
            && name.local_name == "rule"
            && attributes
                .iter()
                .any(|a| a.name.local_name == "native-name" && a.value == "Grid")
        {
            let collapse: Vec<_> = attributes
                .iter()
                .filter(|a| {
                    a.name.local_name == "border-collapse"
                        && a.name.namespace.as_deref() == Some("http://www.w3.org/1996/css")
                })
                .map(|a| a.value.as_str())
                .collect();
            assert_eq!(collapse, ["collapse"]);
            grid_rules += 1;
        }
    }
    assert_eq!(grid_rules, 1);
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    let bytes = &a.artifacts[0].bytes;
    let mut entries = vec![];
    let mut cols = std::collections::BTreeSet::new();
    for event in ::xml::reader::ParserConfig::new().create_reader(bytes.as_slice()) {
        if let ::xml::reader::XmlEvent::StartElement {
            name, attributes, ..
        } = event.unwrap()
        {
            if name.namespace.as_deref() != Some("http://docbook.org/ns/docbook") {
                continue;
            }
            let fields: std::collections::BTreeMap<_, _> = attributes
                .into_iter()
                .map(|a| (a.name.local_name, a.value))
                .collect();
            if name.local_name == "colspec" {
                cols.insert(fields["colname"].clone());
            }
            if name.local_name == "entry" {
                entries.push(fields);
            }
        }
    }
    let document = xml(&a);
    for expected in [
        "<thead", "<tbody", "<row", ">heading", ">second", ">east", ">south",
    ] {
        assert!(
            document.contains(expected),
            "{expected} missing from CALS output"
        );
    }
    assert!(!entries.is_empty());
    let merged = entries
        .iter()
        .find(|v| v.contains_key("namest") && v.contains_key("nameend"))
        .unwrap();
    assert!(cols.contains(&merged["namest"]) && cols.contains(&merged["nameend"]));
    assert_ne!(merged["namest"], merged["nameend"]);
}

#[test]
fn moves_only_the_owned_body_when_source_prose_shares_a_paragraph() {
    let (mut e, _, h) = stage("docbook-inline-body", "1.2");
    let a = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(xml(&a).contains("LEFT</para><para xmlns=\"http://docbook.org/ns/docbook\" role=\"Body\">RIGHT<footnote endnote=\"1\"><para xmlns=\"http://docbook.org/ns/docbook\">orphan</para></footnote>between"), "{}", xml(&a));
}

#[test]
fn reconciles_calls_inside_relocated_bodies() {
    let (mut e, _, h) = stage("docbook-note-nested", "1.2");
    let src = e.hub_document(h).unwrap().value.xml.clone();
    assert!(
        String::from_utf8_lossy(&src)
            .contains("second<link xml:id=\"id_endnoteAnchor-callB\" linkend=\"id_en-orphan\"")
    );
    let err = e.to_docbook(h, Default::default()).unwrap_err();
    assert_eq!(err.code(), "unrepresentable_note_relation");
    assert!(err.diagnostic().unwrap().locator.is_some());
    assert_eq!(
        err.diagnostic().unwrap().part.as_deref(),
        Some("Stories/Story.xml")
    );
    assert_eq!(e.hub_document(h).unwrap().value.xml, src);
    let (mut e, _, h) = stage("docbook-note-exterior", "1.2");
    let out = e.to_docbook(h, Default::default()).unwrap().value;
    let s = xml(&out);
    assert!(
        s.contains("second<footnoteref")
            && s.contains("linkend=\"id_en-orphan\"")
            && s.contains("xml:id=\"id_endnoteAnchor-callB\"")
    );
    assert_eq!(s.matches(">orphan<").count(), 1);
    assert_eq!(s.matches("xml:id=\"id_en-orphan\"").count(), 1);
    for identity in [
        "id_endnoteAnchor-callA",
        "id_en-body",
        "id_endnoteAnchor-callC",
    ] {
        assert_eq!(
            s.matches(&format!("xml:id=\"{identity}\"")).count(),
            1,
            "{identity}"
        );
    }
    // A real exterior call defines the target even when it refers back to itself.
    let (mut e, _, h) = stage("docbook-note-cycle", "1.2");
    let cycle = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(
        xml(&cycle).contains("second<footnoteref")
            && xml(&cycle).contains("linkend=\"id_en-body\"")
    );
    assert_eq!(xml(&cycle).matches("xml:id=\"id_en-body\"").count(), 1);
}

#[test]
fn preserves_scope_when_promoting_or_merging_phrases() {
    let (mut e, _, h) = stage("docbook-scope", "1.2");
    let out = e.to_docbook(h, Default::default()).unwrap().value;
    for bytes in [
        &e.hub_document(h).unwrap().value.xml,
        &out.artifacts[0].bytes,
    ] {
        let mut scopes = vec![];
        for ev in ::xml::reader::ParserConfig::new().create_reader(bytes.as_slice()) {
            if let ::xml::reader::XmlEvent::StartElement {
                name,
                namespace,
                attributes,
            } = ev.unwrap()
                && name.namespace.as_deref() == Some("urn:annotation")
                && name.local_name == "value"
            {
                assert!(attributes.iter().any(|a| a.name.namespace.as_deref()
                    == Some("http://www.w3.org/2001/XMLSchema-instance")
                    && a.name.local_name == "type"
                    && a.value == "Type"));
                scopes.push(namespace.get("").unwrap().to_owned());
            }
        }
        assert_eq!(scopes, ["http://docbook.org/ns/docbook", "urn:changed"]);
    }
    assert!(!xml(&out).contains("inside</a:value></phrase>"));
    assert!(xml(&out).contains(">AB</d:phrase>"), "{}", xml(&out));
}

#[test]
fn records_filtered_only_uses_without_numbering_them() {
    let (mut e, _, h) = stage("docbook-filtered", "1.2");
    let catalog = build_override_catalog(
        e.hub_document(h).unwrap().value,
        OverridePolicy::HistoricalHeuristics,
    )
    .unwrap();
    let data = serde_json::to_value(catalog).unwrap();
    assert_eq!(data["filteredUses"][0]["category"], "character");
    assert_eq!(data["filteredUses"][0]["disposition"], "filteredOnly");
    assert_eq!(
        data["filteredUses"][0]["fullSignature"],
        json!([["letter-spacing", "0.02em"]])
    );
    assert_eq!(data["filteredUses"][0]["sourceRole"], "A");
    let out = e.to_docbook(h, Default::default()).unwrap().value;
    assert!(xml(&out).contains("role=\"A\">filtered</phrase>"));
    assert!(xml(&out).contains("role=\"A character-override-1\">generated</phrase>"));
}

#[test]
fn checks_generated_xml_budgets_before_allocating_nodes_and_text() {
    for (case, nodes, text_bytes, expected) in [
        (
            "docbook-text-growth",
            150_000,
            18_000,
            "DocBook typography text",
        ),
        (
            "docbook-node-growth",
            3100,
            8_000_000,
            "DocBook generated nodes",
        ),
    ] {
        let (mut e, _, h) = stage_with_limits(case, "1.2", 60_000_000, nodes, text_bytes);
        let initial = e.hub_document(h).unwrap().value.xml.clone();
        let result = e.to_docbook(
            h,
            DocBookOptions {
                typography: true,
                ..Default::default()
            },
        );
        assert_eq!(
            result.as_ref().err().map(EngineError::code),
            Some("limit_exceeded"),
            "{case}"
        );
        assert_eq!(
            result.unwrap_err().diagnostic().unwrap().message,
            expected,
            "{case}"
        );
        assert_eq!(e.hub_document(h).unwrap().value.xml, initial);
        if case == "docbook-text-growth" {
            assert!(e.to_docbook(h, Default::default()).is_ok());
        }
    }
}

#[test]
fn binds_many_note_blocks_without_multiplying_variable_identifiers() {
    let (mut e, _, h) = limited_stage("docbook-note-many", "1.2", 1_000_000);
    let src = e.hub_document(h).unwrap().value.xml.clone();
    let result = e.to_docbook(h, Default::default()).unwrap().value;
    assert_eq!(xml(&result).matches(">unit</para>").count(), 180);
    assert_eq!(e.hub_document(h).unwrap().value.xml, src);
}

#[test]
fn rejects_note_graphs_that_have_no_legal_definition_site() {
    for case in ["docbook-note-closed-cycle", "docbook-note-native-foot"] {
        let (mut e, d, h) = stage(case, "1.2");
        let before = e.hub_document(h).unwrap().value.xml.clone();
        let result = e.to_docbook(h, Default::default());
        assert_eq!(
            result.as_ref().err().map(EngineError::code),
            Some("unrepresentable_note_relation"),
            "{case}"
        );
        let error = result.unwrap_err();
        assert!(error.diagnostic().unwrap().locator.is_some());
        assert_eq!(e.hub_document(h).unwrap().value.xml, before);
        assert_eq!(e.source_bytes(d).unwrap().value, support::fixture(case));
    }
}

#[test]
fn bounds_the_shared_catalog_for_an_admitted_legacy_hub() {
    let case = "docbook-legacy-catalog";
    let (e, d, h) = limited_stage(case, "1.0", 700_000);
    let hub = e.hub_document(h).unwrap().value;
    let before = hub.xml.clone();
    let err = build_override_catalog(hub, OverridePolicy::HistoricalHeuristics).unwrap_err();
    assert_eq!(err.code(), "limit_exceeded");
    assert_eq!(
        err.diagnostic().unwrap().message,
        "DocBook fallback style catalog"
    );
    assert_eq!(e.hub_document(h).unwrap().value.xml, before);
    assert_eq!(e.source_bytes(d).unwrap().value, support::fixture(case));
    let (other, _, h) = stage(case, "1.0");
    let all = build_override_catalog(
        other.hub_document(h).unwrap().value,
        OverridePolicy::HistoricalHeuristics,
    )
    .unwrap();
    assert!(all.styles.len() >= 10);
}

#[test]
fn reserves_implicit_binding_nodes_before_emission() {
    let case = "docbook-implicit-bindings";
    let (mut e, d, h) = stage_with_limits(case, "1.2", 60_000_000, 6500, 8_000_000);
    let before = e.hub_document(h).unwrap().value.xml.clone();
    let error = e.to_docbook(h, Default::default()).unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(
        error.diagnostic().unwrap().message,
        "DocBook implicit namespace nodes"
    );
    assert_eq!(e.hub_document(h).unwrap().value.xml, before);
    assert_eq!(e.source_bytes(d).unwrap().value, support::fixture(case));
    let (mut e, _, h) = stage_with_limits(case, "1.2", 60_000_000, 10_000, 140_000);
    let before = e.hub_document(h).unwrap().value.xml.clone();
    let error = e.to_docbook(h, Default::default()).unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(
        error.diagnostic().unwrap().message,
        "DocBook implicit namespace URI bytes"
    );
    assert_eq!(e.hub_document(h).unwrap().value.xml, before);
    let (mut e, _, h) = stage_with_limits(case, "1.2", 60_000_000, 10_000, 8_000_000);
    let article = e.to_docbook(h, Default::default()).unwrap().value;
    assert_eq!(
        xml(&article)
            .matches("<simpara xmlns=\"http://docbook.org/ns/docbook\"><?asciidoc-br?></simpara>")
            .count(),
        1000
    );
}

#[test]
fn preserves_uncalled_authored_anchor_in_foreign_annotation() {
    let case = "docbook-authored-anchor";
    let (mut e, _, h) = stage(case, "1.2");
    let before = e.hub_document(h).unwrap().value.xml.clone();
    assert!(String::from_utf8_lossy(&before).contains("authored-orphan"));
    let out = e.to_docbook(h, Default::default()).unwrap().value;
    for bytes in [before.as_slice(), out.artifacts[0].bytes.as_slice()] {
        use ::xml::reader::XmlEvent::*;
        let mut events = vec![];
        let mut inside = false;
        for event in ::xml::reader::ParserConfig::new().create_reader(bytes) {
            match event.unwrap() {
                StartElement { name, .. }
                    if name.local_name == "annotation-xml"
                        && name.namespace.as_deref()
                            == Some("http://www.w3.org/1998/Math/MathML") =>
                {
                    inside = true
                }
                EndElement { name } if inside && name.local_name == "annotation-xml" => {
                    inside = false
                }
                StartElement {
                    name, attributes, ..
                } if inside => {
                    assert_eq!(
                        name.namespace.as_deref(),
                        Some("http://docbook.org/ns/docbook")
                    );
                    assert_eq!(attributes.len(), 2);
                    assert!(attributes.iter().any(|a| a.name.local_name == "role"
                        && a.name.namespace.is_none()
                        && a.value == "hub:endnote"));
                    assert!(attributes.iter().any(|a| a.name.local_name == "id"
                        && a.name.namespace.as_deref()
                            == Some("http://www.w3.org/XML/1998/namespace")
                        && a.value == "authored-orphan"));
                    events.push(format!("start {}", name.local_name));
                }
                EndElement { name } if inside => events.push(format!("end {}", name.local_name)),
                Characters(text) if inside => events.push(text),
                event if inside => panic!("Unexpected authored annotation event {event:?}"),
                _ => (),
            }
        }
        assert_eq!(events, ["start anchor", "end anchor", "orphan text"]);
    }
    assert_eq!(e.hub_document(h).unwrap().value.xml, before);
}
