mod support;
use idmlflow_core::*;
use serde_json::json;

fn options(paths: bool) -> CompatibilityOptions {
    CompatibilityOptions {
        entrypoint: "P001".into(),
        overrides: [
            ("output-items-not-on-workspace".into(), true.into()),
            ("srcpaths".into(), paths.into()),
        ]
        .into_iter()
        .collect(),
    }
}

fn stages(
    bytes: &[u8],
    options: &CompatibilityOptions,
) -> (Engine, DocumentId, CompoundId, SortedId, TaggedId) {
    limited_stages(bytes, options, 60_000_000)
}
fn limited_stages(
    bytes: &[u8],
    options: &CompatibilityOptions,
    limit: u64,
) -> (Engine, DocumentId, CompoundId, SortedId, TaggedId) {
    stages_with_text_limit(bytes, options, limit, 8_000_000)
}
fn stages_with_text_limit(
    bytes: &[u8],
    options: &CompatibilityOptions,
    limit: u64,
    text: u64,
) -> (Engine, DocumentId, CompoundId, SortedId, TaggedId) {
    stages_with_limits(bytes, options, hub_limits(limit, text))
}
fn hub_limits(limit: u64, text: u64) -> Limits {
    let mut limits = support::test_limits();
    limits.max_package_bytes = 2_000_000.try_into().unwrap();
    limits.max_part_bytes = 2_000_000.try_into().unwrap();
    limits.max_expanded_bytes = 8_000_000.try_into().unwrap();
    limits.max_entries = 500.try_into().unwrap();
    limits.max_xml_depth = 128.try_into().unwrap();
    limits.max_xml_nodes = 150_000.try_into().unwrap();
    limits.max_xml_text_bytes = text.try_into().unwrap();
    limits.max_artifact_bytes = limit.try_into().unwrap();
    limits
}
fn stages_with_limits(
    bytes: &[u8],
    options: &CompatibilityOptions,
    limits: Limits,
) -> (Engine, DocumentId, CompoundId, SortedId, TaggedId) {
    let mut e = Engine::new();
    let d = e.open(bytes, vec![], limits).unwrap().value;
    let c = e.build_compound(d, options.clone()).unwrap().value;
    let s = e.build_sorted(c, options.clone()).unwrap().value;
    let t = e.to_tagged(s, options.clone()).unwrap().value;
    (e, d, c, s, t)
}

fn request(kinds: &[ArtifactKind]) -> ArtifactRequest {
    ArtifactRequest {
        outputs: kinds.to_vec(),
        statistics_instant: None,
        source_context: Default::default(),
    }
}
fn string(set: &ArtifactSet, i: usize) -> &str {
    std::str::from_utf8(&set.artifacts[i].bytes).unwrap()
}

#[test]
fn keeps_content_and_localizes_reference_deviations() {
    use ArtifactKind::*;
    let bytes = support::fixture("hub-final");
    assert!(support::manifest("hub-final").is_empty());
    let opts = options(true);
    let (mut engine, doc, compound, sorted, tagged) = stages(&bytes, &opts);
    let operation = serde_json::from_value(json!({"operation":"toHub","options":opts}))
        .expect("a tagged document must accept the final Hub operation");
    assert!(
        engine
            .resource_requirements(StageRef::Tagged(tagged), operation)
            .unwrap()
            .value
            .is_empty()
    );
    let h = engine.to_hub(tagged, opts.clone()).unwrap();
    let deviations = serde_json::to_string(&h.diagnostics).unwrap();
    assert!(deviations.contains("R001"));
    let stage = StageRef::Hub(h.value);
    let req = request(&[HubXml, HubText, HubWithoutSrcpath]);
    let set = engine.artifacts(stage, req.clone()).unwrap().value;
    let hub = string(&set, 0);
    assert!(hub.contains("numerator-content"));
    assert_eq!(
        engine.hub_document(h.value).unwrap().value.xml.as_slice(),
        hub.as_bytes(),
        "default Hub artifact must expose the adopted XML"
    );
    check_combined_styles(hub);
    assert_eq!(string(&set, 1), "numerator-content tail\nsecond\n");
    assert!(!string(&set, 2).contains("srcpath="));
    assert_eq!(
        engine.artifacts(stage, req).unwrap().value.artifacts[0].bytes,
        set.artifacts[0].bytes
    );
    let report = engine
        .artifacts(StageRef::Compound(compound), request(&[Statistics]))
        .unwrap()
        .value;
    assert!(string(&report, 0).contains("Paragraph Style"));
    assert!(!string(&report, 0).contains("Timestamp:"));
    let preview = engine
        .artifacts(StageRef::Sorted(sorted), request(&[SortedPreview]))
        .unwrap()
        .value;
    assert!(string(&preview, 0).contains("class=\"ParagraphStyle/Shared\""));
    assert_eq!(
        engine
            .artifacts(stage, request(&[SortedXml]))
            .unwrap_err()
            .code(),
        "invalid_artifact_request"
    );
    assert_eq!(engine.source_bytes(doc).unwrap().value, bytes);
    engine.release_stage(StageRef::Tagged(tagged)).unwrap();
    assert_eq!(
        engine
            .artifacts(stage, request(&[HubXml]))
            .unwrap_err()
            .code(),
        "invalid_handle"
    );
}

#[path = "hub/xml_comparison.rs"]
mod xml_comparison;

#[test]
fn keeps_repeated_field_occurrences_inside_their_real_paragraphs() {
    let opts = options(false);
    let (mut engine, _, _, _, tagged) = stages(
        include_bytes!("../../../../tests/fixtures/synthetic/math/repeated-after-break.idml"),
        &opts,
    );
    let h = engine.to_hub(tagged, opts).unwrap().value;
    let set = engine
        .artifacts(StageRef::Hub(h), request(&[ArtifactKind::HubXml]))
        .unwrap()
        .value;
    let mut paragraphs = Vec::<Vec<String>>::new();
    let mut in_para = false;
    for e in xml::reader::ParserConfig::new().create_reader(set.artifacts[0].bytes.as_slice()) {
        match e.unwrap() {
            xml::reader::XmlEvent::StartElement { name, .. } if name.local_name == "para" => {
                in_para = true;
                paragraphs.push(vec![]);
            }
            xml::reader::XmlEvent::EndElement { name } if name.local_name == "para" => {
                in_para = false
            }
            xml::reader::XmlEvent::Characters(v) if in_para => {
                paragraphs.last_mut().unwrap().push(v)
            }
            _ => (),
        }
    }
    assert_eq!(
        paragraphs,
        [vec!["before"], vec!["x"], vec!["before"], vec!["x"]]
    );
}

#[test]
fn validates_metadata_and_keeps_failed_requests_atomic() {
    let opts = options(true);
    let (mut engine, _, compound, _, tagged) = stages(&support::fixture("hub-final"), &opts);
    let h = engine.to_hub(tagged, opts).unwrap().value;
    let mut req = request(&[ArtifactKind::Statistics]);
    let c = StageRef::Compound(compound);
    for invalid in [
        "2025-02-29T12:00:00Z",
        "2024-02-29T12:00:00ZZ",
        "2024-02-29T12:00:00ZtextZ",
    ] {
        req.statistics_instant = Some(invalid.into());
        assert_eq!(
            engine
                .resource_requirements(
                    c,
                    OperationSpec::Artifacts {
                        request: req.clone()
                    }
                )
                .unwrap_err()
                .code(),
            "invalid_artifact_request"
        );
        assert_eq!(
            engine.artifacts(c, req.clone()).unwrap_err().code(),
            "invalid_artifact_request"
        );
    }
    req.statistics_instant = Some("2024-02-29T12:00:00.003Z".into());
    req.source_context.basename = Some("A & B".into());
    let stats = engine.artifacts(c, req).unwrap().value;
    assert!(string(&stats, 0).contains("Timestamp: 2024-02-29T12:00:00.003Z"));
    assert!(string(&stats, 0).contains("A &amp; B.idml"));
    let mut req = request(&[ArtifactKind::HubXml, ArtifactKind::HubXml]);
    assert_eq!(
        engine
            .artifacts(StageRef::Hub(h), req.clone())
            .unwrap_err()
            .code(),
        "invalid_artifact_request"
    );
    req.outputs.pop();
    req.source_context.basename = Some("forbidden\0".into());
    assert_eq!(
        engine.artifacts(StageRef::Hub(h), req).unwrap_err().code(),
        "invalid_artifact_request"
    );
    assert!(
        engine
            .artifacts(StageRef::Hub(h), request(&[ArtifactKind::HubXml]))
            .is_ok()
    );
}

#[test]
fn preserves_annotation_bindings_foreign_text_and_processing_instructions_in_each_mode() {
    let opts = options(true);
    let (mut e, _, _, s, t) = stages(&support::fixture("hub-annotation"), &opts);
    let h = e.to_hub(t, opts.clone()).unwrap().value;
    for (stage, kind) in [
        (StageRef::Hub(h), ArtifactKind::HubXml),
        (StageRef::Hub(h), ArtifactKind::HubWithoutSrcpath),
        (StageRef::Sorted(s), ArtifactKind::SortedXml),
        (StageRef::Tagged(t), ArtifactKind::TaggedXml),
    ] {
        let a = e.artifacts(stage, request(&[kind])).unwrap().value;
        let mut observed = vec![];
        for event in xml::reader::ParserConfig::new()
            .ignore_comments(false)
            .create_reader(a.artifacts[0].bytes.as_slice())
        {
            use xml::reader::XmlEvent::*;
            match event.unwrap() {
                Comment(s) if s == "comment" => observed.push(s),
                ProcessingInstruction { name, data } if name == "source" => {
                    observed.push(data.unwrap())
                }
                StartElement {
                    name,
                    attributes,
                    namespace,
                } if name.namespace.as_deref() == Some("urn:annotation") => {
                    assert_eq!(namespace.get("k"), Some("urn:kind"));
                    assert_eq!(attributes[0].value, "k:term");
                    observed.push(name.local_name);
                }
                Characters(s) | Whitespace(s)
                    if matches!(s.as_str(), "start " | "  \t  " | "  foreign  " | " end") =>
                {
                    observed.push(s)
                }
                _ => (),
            }
        }
        assert_eq!(
            observed,
            [
                "start ",
                "  \t  ",
                "comment",
                "exact",
                "value",
                "  foreign  ",
                " end"
            ],
            "{kind:?}"
        );
    }
    let mut debug = opts;
    debug.overrides.insert("debug".into(), true.into());
    let hd = e.to_hub(t, debug).unwrap().value;
    assert_eq!(
        e.hub_document(h).unwrap().value.xml,
        e.hub_document(hd).unwrap().value.xml
    );
    let a = e
        .artifacts(StageRef::Hub(h), request(&[ArtifactKind::HubText]))
        .unwrap()
        .value;
    assert_eq!(string(&a, 0), "start   \t    foreign   end\n");
}

#[test]
fn retains_index_header_terms_and_their_source_reference_keys() {
    let opts = options(false);
    let (mut engine, _, _, _, tagged) = stages(&support::fixture("references"), &opts);
    let stage = engine
        .artifacts(
            StageRef::Tagged(tagged),
            request(&[ArtifactKind::TaggedXml]),
        )
        .unwrap()
        .value;
    let header = string(&stage, 0)
        .split("<idml2xml:indexterms>")
        .nth(1)
        .unwrap()
        .split("</idml2xml:indexterms>")
        .next()
        .unwrap();
    for token in [
        "page-reference=\"placement\"",
        "<primary>Art</primary>",
        "<secondary sortas=\"ink\">Ink</secondary>",
        "hub:not-placed-on-page",
        "<primary>Color</primary>",
        "<see",
    ] {
        assert!(
            header.contains(token),
            "missing {token} in tagged index header {header}"
        );
    }
}

#[test]
fn charges_encoded_artifacts_before_publishing_the_set() {
    let opts = options(false);
    let (mut engine, _, _, _, tagged) =
        limited_stages(&support::fixture("hub-final"), &opts, 60_000);
    let h = engine.to_hub(tagged, opts).unwrap().value;
    let stage = StageRef::Hub(h);
    let mut req = request(&[ArtifactKind::HubXml, ArtifactKind::HubText]);
    req.source_context.basename = Some("&".repeat(7000));
    let good = engine.artifacts(stage, req.clone()).unwrap().value;
    assert!(good.artifacts[0].bytes.len() > 35_000);
    assert_eq!(string(&good, 1), "numerator-content tail\nsecond\n");
    req.outputs[1] = ArtifactKind::HubWithoutSrcpath;
    assert_eq!(
        engine.artifacts(stage, req).unwrap_err().code(),
        "limit_exceeded"
    );
    assert!(
        engine
            .artifacts(stage, request(&[ArtifactKind::HubXml]))
            .is_ok()
    );
}

#[test]
fn exposes_the_selected_hub_entrypoint_and_compatibility_version() {
    let (mut engine, _, _, _, tagged) = stages(&support::fixture("hub-final"), &options(false));
    for (profile, version, mathtype, fields, pi) in [
        ("P001", "1.0", "yes+wmf", true, true),
        ("P002", "1.2", "no", false, false),
        ("P005", "1.2", "yes", false, false),
        ("P009", "1.2", "yes+wmf", true, true),
    ] {
        let mut opts = CompatibilityOptions {
            entrypoint: profile.into(),
            ..Default::default()
        };
        if profile == "P001" {
            opts.overrides.insert("hub-version".into(), version.into());
        }
        let h = engine.to_hub(tagged, opts).unwrap().value;
        let out = engine
            .artifacts(StageRef::Hub(h), request(&[ArtifactKind::HubXml]))
            .unwrap()
            .value;
        assert_eq!(out.effective_options.entrypoint, profile);
        assert_eq!(out.effective_options.values["hub-version"], version);
        assert_eq!(out.effective_options.values["mathtype2mml"], mathtype);
        assert_eq!(
            out.effective_options.values["build-MathML-from-MathTools"],
            fields
        );
        assert_eq!(string(&out, 0).contains("<?xml-model"), pi);
        if version == "1.0" {
            assert!(string(&out, 0).contains("<Body "));
            assert!(string(&out, 0).contains("<parastyles>"));
        }
    }
}

#[test]
fn applies_the_named_spacing_only_before_a_matching_paragraph() {
    let opts = options(false);
    let (mut engine, _, _, _, t) = stages(&support::fixture("hub-spacing"), &opts);
    let h = engine.to_hub(t, opts).unwrap().value;
    let out = engine
        .artifacts(StageRef::Hub(h), request(&[ArtifactKind::HubXml]))
        .unwrap()
        .value;
    let margins: Vec<_> = xml::reader::ParserConfig::new()
        .create_reader(out.artifacts[0].bytes.as_slice())
        .into_iter()
        .filter_map(|e| {
            if let xml::reader::XmlEvent::StartElement {
                name, attributes, ..
            } = e.unwrap()
                && name.local_name == "para"
            {
                return Some(
                    attributes
                        .into_iter()
                        .find(|a| a.name.local_name == "margin-bottom")
                        .map(|a| a.value),
                );
            }
            None
        })
        .collect();
    assert_eq!(margins, [Some("7pt".into()), None]);
}

fn review_output(name: &str, k: ArtifactKind, options: CompatibilityOptions) -> Vec<u8> {
    let (mut e, _, c, s, t) = stages(&support::fixture(name), &options);
    let stage = match k {
        ArtifactKind::CompoundXml | ArtifactKind::Statistics => StageRef::Compound(c),
        ArtifactKind::SortedXml => StageRef::Sorted(s),
        ArtifactKind::TaggedXml => StageRef::Tagged(t),
        _ => StageRef::Hub(e.to_hub(t, options).unwrap().value),
    };
    e.artifacts(stage, request(&[k]))
        .unwrap()
        .value
        .artifacts
        .remove(0)
        .bytes
}
fn review_text_paths(bytes: &[u8]) -> Vec<(Vec<(String, String)>, String)> {
    use xml::reader::XmlEvent::*;
    let mut out = vec![];
    let mut path = vec![];
    for e in xml::reader::ParserConfig::new().create_reader(bytes) {
        match e.unwrap() {
            StartElement {
                name, attributes, ..
            } => {
                let key = attributes
                    .iter()
                    .find(|a| matches!(a.name.local_name.as_str(), "href" | "role"))
                    .map_or("", |a| &a.value);
                path.push((
                    format!(
                        "{{{}}}{}",
                        name.namespace.unwrap_or_default(),
                        name.local_name
                    ),
                    key.to_owned(),
                ));
            }
            EndElement { .. } => {
                path.pop();
            }
            Characters(v) | Whitespace(v) | CData(v) => out.push((path.clone(), v)),
            _ => (),
        }
    }
    out
}
#[test]
fn review_bare_note_slices() {
    let data = review_output("hub-review-notes", ArtifactKind::TaggedXml, options(false));
    let blocks: Vec<_> = review_text_paths(&data)
        .into_iter()
        .filter(|(p, _)| {
            p.last()
                .is_some_and(|(q, _)| q == "{http://transpect.io/idml2xml}genPara")
        })
        .map(|(_, s)| s)
        .collect();
    assert_eq!(blocks, ["main", "é😀first", "第二"]);
}
#[test]
fn review_sorted_xml_space() {
    let data = review_output("hub-review-spaces", ArtifactKind::SortedXml, options(false));
    let observed: Vec<_> = review_text_paths(&data)
        .into_iter()
        .filter_map(|(p, v)| {
            let n = &p.last()?.0;
            if [
                "{}FromPackageRoot",
                "{}Delimiter",
                "{}Inherited",
                "{}Reset",
                "{}Nbsp",
            ]
            .contains(&n.as_str())
            {
                Some((n.clone(), v))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        observed,
        [
            ("{}FromPackageRoot".into(), " ".into()),
            ("{}Delimiter".into(), " ".into()),
            ("{}Inherited".into(), " \t ".into()),
            ("{}Nbsp".into(), "\u{a0}".into())
        ]
    );
}
#[test]
fn review_foreign_homonyms() {
    for allow in [false, true] {
        let mut o = options(false);
        o.overrides.insert("discard-tagging".into(), false.into());
        if allow {
            o.overrides.insert(
                "hub-other-elementnames-whitelist".into(),
                "ex:para,ex:genSpan".into(),
            );
        }
        let data = review_output("hub-review-foreign", ArtifactKind::HubXml, o);
        let paragraph = "{http://docbook.org/ns/docbook}para";
        let body: Vec<_> = review_text_paths(&data)
            .into_iter()
            .filter(|(p, _)| p.iter().any(|(q, _)| q == paragraph))
            .map(|(p, v)| (p.last().unwrap().0.clone(), v))
            .collect();
        let expected = if allow {
            vec![
                (paragraph.into(), "start".into()),
                ("{urn:review}para".into(), "foreign-para".into()),
                ("{urn:review}genSpan".into(), "foreign-span".into()),
                (paragraph.into(), "end".into()),
            ]
        } else {
            vec![(paragraph.into(), "startend".into())]
        };
        assert_eq!(body, expected);
    }
}
#[test]
fn review_nested_text_links() {
    let data = review_output("hub-review-links", ArtifactKind::HubXml, options(false));
    let observed: Vec<_> = review_text_paths(&data)
        .into_iter()
        .filter(|(_, v)| ["outer-before", "nested", "outer-after"].contains(&v.as_str()))
        .map(|(p, v)| {
            (
                p.into_iter()
                    .filter(|(n, _)| n.ends_with("}link"))
                    .map(|(_, v)| v)
                    .collect::<Vec<_>>(),
                v,
            )
        })
        .collect();
    let outer = "https://example.org/outer".to_owned();
    let inner = "https://example.org/inner".to_owned();
    assert_eq!(
        observed,
        [
            (vec![outer.clone()], "outer-before".into()),
            (vec![outer.clone(), inner], "nested".into()),
            (vec![outer], "outer-after".into())
        ]
    );
    assert_eq!(
        String::from_utf8(data)
            .unwrap()
            .matches("https://example.org/outer")
            .count(),
        1,
        "one contiguous outer text-source link"
    );
}
#[test]
fn review_nested_numbering() {
    let xml = review_output("hub-review-numbering", ArtifactKind::HubXml, options(false));
    let ids: Vec<_> = review_text_paths(&xml)
        .into_iter()
        .filter(|(p, _)| p.last().is_some_and(|(_, r)| r == "hub:identifier"))
        .map(|(_, v)| v)
        .collect();
    assert_eq!(ids, ["1.", "1.1", "N 1.1.1.", "1.2"]);
    assert_eq!(
        review_output(
            "hub-review-numbering",
            ArtifactKind::HubText,
            options(false)
        ),
        b"1.One\n1.1Two\nN 1.1.1.Three\n1.2Four\n"
    );
}

fn check_combined_styles(hub: &str) {
    use std::collections::BTreeMap;
    use xml::reader::XmlEvent::StartElement;
    let mut rules = BTreeMap::new();
    let mut roles = vec![];
    for e in xml::reader::ParserConfig::new().create_reader(hub.as_bytes()) {
        if let StartElement {
            name, attributes, ..
        } = e.unwrap()
        {
            let attr = |ns: Option<&str>, key: &str| {
                attributes
                    .iter()
                    .find(|a| a.name.namespace.as_deref() == ns && a.name.local_name == key)
                    .map(|a| a.value.clone())
            };
            match (name.namespace.as_deref(), name.local_name.as_str()) {
                (Some("http://www.w3.org/1996/css"), "rule") => {
                    let n = attr(None, "name").unwrap();
                    if n == "para__Shared_para-background" {
                        assert_eq!(
                            attr(Some("http://www.w3.org/1996/css"), "padding-top").as_deref(),
                            Some("2pt")
                        );
                    }
                    assert!(
                        rules
                            .insert(n, attr(None, "layout-type").unwrap())
                            .is_none()
                    );
                }
                (Some("http://docbook.org/ns/docbook"), "sidebar" | "para" | "phrase") => {
                    if name.local_name == "sidebar" {
                        assert_eq!(attr(None, "remap").as_deref(), Some("hub:para-background"));
                    }
                    if let Some(role) = attr(None, "role") {
                        roles.push((name.local_name, role));
                    }
                }
                _ => (),
            }
        }
    }
    let exp = [
        ("sidebar", "para__Shared_para-background", "object"),
        ("para", "para__Shared", "para"),
        ("phrase", "inline__Shared", "inline"),
        ("phrase", "inline__Shared", "inline"),
        ("para", "para__Shared", "para"),
        ("phrase", "inline__Shared", "inline"),
    ];
    assert_eq!(roles.len(), exp.len());
    for ((elem, role), (tag, key, layout)) in roles.iter().zip(exp) {
        assert_eq!((elem.as_str(), role.as_str()), (tag, key));
        assert_eq!(rules.get(role).map(String::as_str), Some(layout));
    }
    let body_paths: Vec<_> = review_text_paths(hub.as_bytes())
        .into_iter()
        .filter_map(|(p, text)| {
            let chain: Vec<_> = p
                .into_iter()
                .filter(|(q, _)| {
                    q.ends_with("}sidebar") || q.ends_with("}para") || q.ends_with("}phrase")
                })
                .filter(|(_, r)| !r.is_empty())
                .map(|(_, r)| r)
                .collect();
            if chain.is_empty() {
                None
            } else {
                Some((chain, text))
            }
        })
        .collect();
    assert_eq!(body_paths.len(), 3);
    for ((roles, value), expected) in
        body_paths
            .into_iter()
            .zip(["numerator-content", "\u{ad} tail", "second"])
    {
        assert_eq!(value, expected);
        assert_eq!(
            roles,
            [
                "para__Shared_para-background",
                "para__Shared",
                "inline__Shared"
            ]
        );
    }
    assert!(hub.contains("srcpath="));
}
#[test]
fn review_rejects_misbound_combined_roles() {
    let hub = String::from_utf8(review_output(
        "hub-final",
        ArtifactKind::HubXml,
        options(true),
    ))
    .unwrap();
    let changed = hub.replacen("role=\"para__Shared\"", "role=\"inline__Shared\"", 1);
    assert_ne!(hub, changed);
    assert!(
        std::panic::catch_unwind(|| check_combined_styles(&changed)).is_err(),
        "style roles must identify their actual target"
    );
}

#[test]
fn review_derived_mode_limits_with_an_inherited_unused_binding() {
    let opts = options(false);
    let (mut e, _, _, _, t) = stages_with_text_limit(
        &support::fixture("hub-review-bindings"),
        &opts,
        500_000,
        30_000,
    );
    let h = e.to_hub(t, opts).unwrap().value;
    for kind in [ArtifactKind::HubText, ArtifactKind::HubWithoutSrcpath] {
        let mut req = request(&[kind]);
        let ok = e.artifacts(StageRef::Hub(h), req.clone()).unwrap().value;
        if kind == ArtifactKind::HubText {
            assert_eq!(string(&ok, 0), "x\n");
        } else {
            let mut rows = 0;
            for ev in
                xml::reader::ParserConfig::new().create_reader(ok.artifacts[0].bytes.as_slice())
            {
                if let xml::reader::XmlEvent::StartElement {
                    name, namespace, ..
                } = ev.unwrap()
                    && name.local_name == "mrow"
                {
                    rows += 1;
                    assert_eq!(namespace.get("u").unwrap().len(), 2059);
                }
            }
            assert_eq!(rows, 24);
            assert_eq!(string(&ok, 0).matches("urn:unused:").count(), 1);
        }
        req.source_context.basename = Some("a".repeat(32_000));
        let result = e.artifacts(StageRef::Hub(h), req);
        assert!(
            matches!(result,Err(ref e) if e.code()=="limit_exceeded"),
            "{kind:?} must validate the complete contextual input"
        );
    }
}

fn check_field_links(fixture: &str, expected: &[(&str, bool, &[&str])]) {
    let opts = CompatibilityOptions {
        entrypoint: "P001".into(),
        overrides: [("output-items-not-on-workspace".into(), true.into())]
            .into_iter()
            .collect(),
    };
    let mut limits = hub_limits(60_000_000, 8_000_000);
    limits.max_media_cache_bytes = 8_000_000.try_into().unwrap();
    let (mut engine, _, _, _, tagged) =
        stages_with_limits(&support::fixture(fixture), &opts, limits);
    if fixture == "hub-fields-in-link" {
        let last = engine
            .tagged_document(tagged)
            .unwrap()
            .value
            .math_tools_fields
            .last()
            .unwrap();
        assert!(
            last.attachment.before.is_none(),
            "tail field exercises the append slot"
        );
    }
    let hub = engine.to_hub(tagged, opts).unwrap().value;
    let xml = &engine.hub_document(hub).unwrap().value.xml;
    use std::collections::BTreeSet;
    use xml::reader::XmlEvent;
    const DB: &str = "http://docbook.org/ns/docbook";
    const MATH: &str = "http://www.w3.org/1998/Math/MathML";
    let mut opened = BTreeSet::new();
    let mut observed = Vec::new();
    let mut links = Vec::new();
    let mut paragraphs = 0;
    let mut equations = 0;
    let mut identifiers = 0;
    for event in xml::reader::ParserConfig::new().create_reader(xml.as_slice()) {
        match event.unwrap() {
            XmlEvent::StartElement {
                name, attributes, ..
            } => {
                let attr = |uri, local| {
                    attributes
                        .iter()
                        .find(|a| {
                            a.name.namespace.as_deref() == Some(uri) && a.name.local_name == local
                        })
                        .map(|a| a.value.clone())
                        .unwrap()
                };
                match (name.namespace.as_deref(), name.local_name.as_str()) {
                    (Some(DB), "para") => paragraphs += 1,
                    (Some(DB), "inlineequation") => equations += 1,
                    (Some(MATH), "mi") => identifiers += 1,
                    (Some(DB), "link") => {
                        let href = attr("http://www.w3.org/1999/xlink", "href");
                        assert!(opened.insert(href.clone()), "split hyperlink {href}");
                        links.push(href);
                    }
                    (Some(DB), "anchor") => observed.push((
                        attr("http://www.w3.org/XML/1998/namespace", "id"),
                        false,
                        links.clone(),
                    )),
                    _ => (),
                }
            }
            XmlEvent::EndElement { name } => {
                match (name.namespace.as_deref(), name.local_name.as_str()) {
                    (Some(DB), "para") => paragraphs -= 1,
                    (Some(DB), "inlineequation") => equations -= 1,
                    (Some(MATH), "mi") => identifiers -= 1,
                    (Some(DB), "link") => {
                        links.pop().unwrap();
                    }
                    _ => (),
                }
            }
            XmlEvent::Characters(v) | XmlEvent::Whitespace(v) | XmlEvent::CData(v)
                if paragraphs > 0 =>
            {
                assert_eq!(equations, identifiers);
                observed.push((v, equations > 0, links.clone()));
            }
            _ => (),
        }
    }
    let expected: Vec<(String, bool, Vec<String>)> = expected
        .iter()
        .map(|(text, math, links)| {
            (
                text.to_string(),
                *math,
                links
                    .iter()
                    .map(|name| format!("https://example.org/{name}"))
                    .collect(),
            )
        })
        .collect();
    let expected_links: BTreeSet<_> = expected
        .iter()
        .flat_map(|(_, _, chain)| chain.iter().cloned())
        .collect();
    assert_eq!(opened, expected_links);
    assert_eq!(observed, expected);
}
#[test]
fn math_field_before_text_link_keeps_its_own_ancestry() {
    check_field_links(
        "hub-field-before-link",
        &[
            ("x", true, &[]),
            ("outer-before", false, &["outer"]),
            ("nested", false, &["outer", "inner"]),
            ("outer-after", false, &["outer"]),
            ("one image", false, &["itemA"]),
            ("one image", false, &["itemB"]),
        ],
    );
}
#[test]
fn math_fields_inside_text_links_keep_their_own_ancestry() {
    check_field_links(
        "hub-fields-in-link",
        &[
            ("outer-before", false, &["outer"]),
            ("o", true, &["outer"]),
            ("id_DUK_731", false, &["outer"]),
            ("i", true, &["outer", "inner"]),
            ("nested", false, &["outer", "inner"]),
            ("j", true, &["outer", "inner"]),
            ("outer-after", false, &["outer"]),
            ("p", true, &["outer"]),
            ("one image", false, &["itemA"]),
            ("one image", false, &["itemB"]),
            ("q", true, &["tail"]),
        ],
    );
}

#[test]
fn review_reserves_media_ids_across_stems_and_occurrences() {
    let opts = options(false);
    let (mut e, _, _, _, t) = stages(&support::fixture("media-geometry-and-identities"), &opts);
    let h = e.to_hub(t, opts).unwrap().value;
    let hub = e.hub_document(h).unwrap().value;
    let xml = std::str::from_utf8(&hub.xml).unwrap();
    for suffix in ["shape", "shape_2", "shape_2_2"] {
        assert_eq!(
            xml.matches(&format!("_{suffix}\"")).count(),
            1,
            "{}",
            suffix
        );
    }
}
