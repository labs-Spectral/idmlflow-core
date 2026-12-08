#[allow(dead_code)]
mod support;

use idmlflow_core::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const DB: &str = "http://docbook.org/ns/docbook";
const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const ODS_MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";

fn stage(case: &str, budget: u64) -> (Engine, DocumentId, HubId) {
    stage_version(case, budget, "1.2")
}

fn stage_version(case: &str, budget: u64, version: &str) -> (Engine, DocumentId, HubId) {
    stage_with_xml_nodes(case, budget, version, 150_000)
}

fn stage_with_xml_nodes(
    case: &str,
    budget: u64,
    version: &str,
    nodes: u64,
) -> (Engine, DocumentId, HubId) {
    let mut engine = Engine::new();
    let limits = serde_json::from_value(json!({
        "maxPackageBytes":2000000,"maxPartBytes":2000000,"maxExpandedBytes":8000000,
        "maxEntries":500,"maxXmlDepth":128,"maxXmlNodes":nodes,"maxXmlTextBytes":8000000,
        "maxMediaCacheBytes":2000000,"maxArtifactBytes":budget
    }))
    .unwrap();
    let doc = engine
        .open(&support::fixture(case), support::manifest(case), limits)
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

#[test]
fn bounds_ods_xml_nodes_including_cell_text() {
    let (mut engine, _, hub) = stage_with_xml_nodes("expert-style-exports", 6_000_000, "1.2", 100);
    assert!(engine.styles(hub, request(&["css"], None)).is_ok());
    let Err(error) = engine.styles(hub, request(&["ods"], None)) else {
        panic!("ODS cell text exceeded the node limit");
    };
    assert_eq!(error.code(), "limit_exceeded");
    assert!(engine.hub_document(hub).is_ok());
}

fn request(outputs: &[&str], mapping: Option<Value>) -> StyleExportRequest {
    let mut request = json!({"profileVersion": 1, "outputs": outputs});
    if let Some(mapping) = mapping {
        request["mapping"] = mapping;
    }
    serde_json::from_value(request).unwrap()
}

fn artifact(set: &ArtifactSet, kind: ArtifactKind) -> &Artifact {
    set.artifacts.iter().find(|a| a.kind == kind).unwrap()
}

fn xml_events(bytes: &[u8]) -> impl Iterator<Item = xml::reader::XmlEvent> + '_ {
    xml::EventReader::new(bytes).into_iter().map(Result::unwrap)
}

struct Ods(Vec<(String, Vec<Vec<String>>)>);

impl Ods {
    fn load(bytes: &[u8]) -> Self {
        let zip = rawzip::ZipArchive::from_slice(bytes).unwrap();
        let mut entries = zip.entries();
        let first = entries.next_entry().unwrap().unwrap();
        assert_eq!(first.file_path().as_ref(), b"mimetype");
        assert_eq!(first.compression_method(), rawzip::CompressionMethod::STORE);
        assert_eq!(u16::from_le_bytes(bytes[28..30].try_into().unwrap()), 0);
        assert_eq!(u16::from_le_bytes(bytes[6..8].try_into().unwrap()) & 8, 0);
        assert_eq!(
            u32::from_le_bytes(bytes[18..22].try_into().unwrap()) as usize,
            ODS_MIME.len()
        );
        assert_eq!(
            zip.get_entry(first.wayfinder()).unwrap().data(),
            ODS_MIME.as_bytes()
        );
        let mut files = BTreeMap::new();
        while let Some(e) = entries.next_entry().unwrap() {
            use std::io::Read;
            let entry = zip.get_entry(e.wayfinder()).unwrap();
            let mut data = Vec::new();
            if e.compression_method() == rawzip::CompressionMethod::STORE {
                entry
                    .verifying_reader(entry.data())
                    .read_to_end(&mut data)
                    .unwrap();
            } else {
                let decoder = flate2::read::DeflateDecoder::new(entry.data());
                entry
                    .verifying_reader(decoder)
                    .read_to_end(&mut data)
                    .unwrap();
            }
            files.insert(
                e.file_path().try_normalize().unwrap().as_ref().to_owned(),
                data,
            );
        }
        assert!(xml_events(&files["META-INF/manifest.xml"]).any(|event| matches!(
            event, xml::reader::XmlEvent::StartElement { attributes, .. }
                if attributes.iter().any(|a| a.name.local_name == "full-path" && a.value == "/")
                   && attributes.iter().any(|a| a.name.local_name == "media-type" && a.value == ODS_MIME)
        )));
        let mut workbook = Self(vec![]);
        let mut in_cell = false;
        let mut declared_columns = 0;
        for event in xml_events(&files["content.xml"]) {
            use xml::reader::XmlEvent::*;
            match event {
                StartElement {
                    name, attributes, ..
                } if name.namespace.as_deref() == Some(TABLE) => match name.local_name.as_str() {
                    "table" => {
                        declared_columns = 0;
                        workbook.0.push((
                            attributes
                                .iter()
                                .find(|a| a.name.local_name == "name")
                                .unwrap()
                                .value
                                .clone(),
                            vec![],
                        ));
                    }
                    "table-column" => {
                        assert!(workbook.0.last().unwrap().1.is_empty());
                        declared_columns += attributes
                            .iter()
                            .find(|a| a.name.local_name == "number-columns-repeated")
                            .map_or(1, |a| a.value.parse::<usize>().unwrap());
                    }
                    "table-row" => workbook.0.last_mut().unwrap().1.push(vec![]),
                    "table-cell" => {
                        assert!(
                            attributes
                                .iter()
                                .any(|a| a.name.local_name == "value-type" && a.value == "string")
                        );
                        workbook
                            .0
                            .last_mut()
                            .unwrap()
                            .1
                            .last_mut()
                            .unwrap()
                            .push(String::new());
                        in_cell = true;
                    }
                    _ => {}
                },
                StartElement { name, .. } if in_cell && name.local_name == "s" => {
                    assert_eq!(name.namespace.as_deref(), Some(TEXT));
                    workbook
                        .0
                        .last_mut()
                        .unwrap()
                        .1
                        .last_mut()
                        .unwrap()
                        .last_mut()
                        .unwrap()
                        .push(' ');
                }
                StartElement { name, .. } if in_cell && name.local_name == "p" => {
                    assert_eq!(name.namespace.as_deref(), Some(TEXT));
                }
                EndElement { name } if name.local_name == "table-cell" => in_cell = false,
                EndElement { name }
                    if name.local_name == "table" && name.namespace.as_deref() == Some(TABLE) =>
                {
                    let (sheet, rows) = workbook.0.last().unwrap();
                    assert_eq!(
                        declared_columns,
                        rows[0].len(),
                        "column coverage for {sheet}"
                    );
                }
                Characters(s) | Whitespace(s) if in_cell => {
                    workbook
                        .0
                        .last_mut()
                        .unwrap()
                        .1
                        .last_mut()
                        .unwrap()
                        .last_mut()
                        .unwrap()
                        .push_str(&s);
                }
                _ => {}
            }
        }
        workbook
    }
    fn sheet_names(&self) -> Vec<&str> {
        self.0
            .iter()
            .map(|(name, rows)| {
                assert!(rows.len() >= 2);
                name.as_str()
            })
            .collect()
    }
}

#[test]
fn legacy_multiword_ambiguities_use_the_emitted_role_with_or_without_an_override() {
    for (case, expected) in [
        (
            "expert-style-multiword-legacy",
            &[("Shared Name", "para"), ("Shared Name", "phrase")][..],
        ),
        (
            "expert-style-multiword-override",
            &[
                ("Shared Name", "para"),
                ("Shared Name", "phrase"),
                ("Shared Name paragraph-override-1", "para"),
            ],
        ),
    ] {
        let (mut engine, _, hub) = stage_version(case, 6_000_000, "1.0");
        let rule = json!({"selector":".Shared.Name","operation":{"delete":false}});
        let mut rules = vec![rule.clone()];
        let override_rule =
            json!({"selector":".Shared.Name.paragraph-override-1","operation":{"unwrap":false}});
        if expected.len() > 2 {
            rules.push(override_rule.clone());
        }
        let set = engine
            .styles(hub, request(&["coverageReport"], Some(json!(rules))))
            .unwrap()
            .value;
        let report: Value = serde_json::from_slice(&set.artifacts[0].bytes).unwrap();
        assert_eq!(report["covered"], json!([]), "{case}");
        assert_eq!(report["uncovered"], json!([]), "{case}");
        assert_eq!(report["unusedSelectors"], json!([]), "{case}");
        let ambiguous = report["ambiguities"].as_array().unwrap();
        assert_eq!(ambiguous.len(), expected.len());
        if case == "expert-style-multiword-override" {
            let paragraph = report["catalog"]["styles"]
                .as_array()
                .unwrap()
                .iter()
                .find(|style| style["key"]["category"] == "paragraph")
                .unwrap();
            assert_eq!(paragraph["nativeName"], "Display Name");
            assert_eq!(paragraph["hubName"], "Display_Name");
            assert_eq!(paragraph["projectedRole"], "Shared Name");
        }
        for (usage, (role, tag)) in ambiguous.iter().zip(expected) {
            assert_eq!(usage["role"], *role);
            assert_eq!(usage["tag"], *tag);
            assert_eq!(usage["conflictingRole"], "Shared Name");
            assert_eq!(
                &usage["proposedRule"],
                if *role == "Shared Name" {
                    &rule
                } else {
                    &override_rule
                }
            );
            assert_eq!(
                usage["sourceStyles"],
                json!([
                    {"category":"paragraph","nativeId":"ParagraphStyle/Shared Name"},
                    {"category":"character","nativeId":"CharacterStyle/Shared Name"}
                ])
            );
        }
    }
}

#[test]
fn sorts_unicode_decimal_styles_without_renaming_the_roles() {
    let (mut engine, _, hub) = stage("expert-style-unicode-decimals", 6_000_000);
    let set = engine
        .styles(hub, request(&["templateJson", "ods", "css"], None))
        .unwrap()
        .value;
    let template: Value =
        serde_json::from_slice(&artifact(&set, ArtifactKind::TemplateJson).bytes).unwrap();
    let expected = [
        json!({"selector":".Body２.paragraph-override-1","operation":{}}),
        json!({"selector":".Body１０.paragraph-override-1","operation":{}}),
    ];
    assert_eq!(
        &template.as_array().unwrap()[3..],
        expected,
        "template decimal order"
    );
    let css = std::str::from_utf8(&artifact(&set, ArtifactKind::Css).bytes).unwrap();
    assert!(css.find(".Body２ {").unwrap() < css.find(".Body１０ {").unwrap());
    let ods = Ods::load(&artifact(&set, ArtifactKind::Ods).bytes);
    assert_eq!(&ods.0[0].1[1][..2], ["Body２", "Body２"]);
    assert_eq!(&ods.0[0].1[2][..2], ["Body１０", "Body１０"]);
}

fn override_roles(bytes: &[u8]) -> BTreeSet<String> {
    xml_events(bytes)
        .filter_map(|event| match event {
            xml::reader::XmlEvent::StartElement {
                name, attributes, ..
            } if name.namespace.as_deref() == Some(DB) => attributes
                .into_iter()
                .find(|a| a.name.local_name == "role")
                .map(|a| a.value),
            _ => None,
        })
        .flat_map(|roles| {
            roles
                .split_whitespace()
                .filter(|r| r.contains("-override-"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn override_selectors(css: &str) -> BTreeSet<String> {
    css.lines()
        .filter_map(|line| line.strip_prefix('.')?.strip_suffix(" {"))
        .filter(|selector| selector.contains("-override-"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn exports_actual_ods_and_consistent_override_selectors() {
    let (mut engine, doc, h) = stage("expert-style-exports", 6_000_000);
    let mapping = json!([
        {"selector":".Accent2.character-override-1","operation":{"delete":false,"unwrap":false}},
        {"selector":".Body10.paragraph-override-1","operation":{"unwrap":false}}
    ]);
    let requested = request(
        &["css", "ods", "templateJson", "coverageReport"],
        Some(mapping.clone()),
    );
    let preflight = OperationSpec::Styles {
        request: requested.clone(),
    };
    assert!(
        engine
            .resource_requirements(StageRef::Hub(h), preflight)
            .unwrap()
            .value
            .is_empty()
    );
    let output = engine.styles(h, requested.clone()).unwrap();
    assert_eq!(output.versions.schema_version, 1);
    let set = output.value;
    assert_eq!(
        set.artifacts.iter().map(|a| a.kind).collect::<Vec<_>>(),
        [
            ArtifactKind::Css,
            ArtifactKind::Ods,
            ArtifactKind::TemplateJson,
            ArtifactKind::CoverageReport
        ]
    );
    let docbook = engine.to_docbook(h, Default::default()).unwrap().value;
    let css = std::str::from_utf8(&artifact(&set, ArtifactKind::Css).bytes).unwrap();
    assert_eq!(
        override_selectors(css),
        override_roles(&docbook.artifacts[0].bytes)
    );
    assert_eq!(
        override_selectors(css),
        ["character-override-1".into(), "paragraph-override-1".into()].into()
    );
    assert!(css.contains("font-family: \"Source Serif 4\";"));
    assert!(css.find(".Body2 {").unwrap() < css.find(".Body10 {").unwrap());
    assert!(!css.contains("letter-spacing"));

    let ods = Ods::load(&artifact(&set, ArtifactKind::Ods).bytes);
    let expected_nonempty_sheets = [
        "paragraph",
        "character",
        "paragraph_overrides",
        "character_overrides",
    ];
    assert_eq!(ods.sheet_names(), expected_nonempty_sheets);
    assert_eq!(
        ods.0[0].1[0],
        ["name", "native-name", "font-family", "font-size"]
    );
    assert_eq!(ods.0[0].1[1], ["Body2", "Body2", "Source Serif 4", "10pt"]);
    assert_eq!(ods.0[3].1[0], ["role", "applied_to", "font-size"]);
    assert_eq!(
        ods.0[3].1[1],
        ["character-override-1", "Accent10, Accent2", "11pt"]
    );

    let template: Value =
        serde_json::from_slice(&artifact(&set, ArtifactKind::TemplateJson).bytes).unwrap();
    assert_eq!(
        template,
        json!([
            {"selector":".Accent2","operation":{}},
            {"selector":".Accent2.character-override-1","operation":{}},
            {"selector":".Accent10.character-override-1","operation":{}},
            {"selector":".Body2.paragraph-override-1","operation":{}},
            {"selector":".Body10.paragraph-override-1","operation":{}}
        ])
    );
    let roundtrip = engine
        .styles(h, request(&["coverageReport"], Some(template)))
        .unwrap()
        .value;
    let roundtrip: Value = serde_json::from_slice(&roundtrip.artifacts[0].bytes).unwrap();
    assert_eq!(roundtrip["covered"].as_array().unwrap().len(), 5);
    assert_eq!(roundtrip["uncovered"], json!([]));

    let audit: Value =
        serde_json::from_slice(&artifact(&set, ArtifactKind::CoverageReport).bytes).unwrap();
    assert_eq!(audit["profileVersion"], 1);
    assert_eq!(audit["catalog"]["policy"], "historicalHeuristics");
    let style = audit["catalog"]["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|style| style["nativeName"] == "Body2")
        .unwrap();
    assert_eq!(style["groupPath"], json!(["Fiction"]));
    assert_eq!(style["key"]["nativeId"], "ParagraphStyle/Body2");
    assert_eq!(audit["covered"].as_array().unwrap().len(), 2);
    assert_eq!(audit["uncovered"].as_array().unwrap().len(), 3);
    assert_eq!(audit["ambiguities"], json!([]));
    assert_eq!(
        audit["covered"][0]["operation"],
        json!({"delete":false,"unwrap":false})
    );
    assert_eq!(audit["covered"][1]["operation"], json!({"unwrap":false}));
    assert_eq!(audit["operationsApplied"], false);
    assert_eq!(
        audit["catalog"]["filteredUses"][0]["fullSignature"],
        json!([["letter-spacing", "0.03em"]])
    );
    let all = serde_json::from_value(json!({
        "profileVersion":1,"outputs":["coverageReport"],"overridePolicy":"allProperties"
    }))
    .unwrap();
    let all: Value =
        serde_json::from_slice(&engine.styles(h, all).unwrap().value.artifacts[0].bytes).unwrap();
    assert_eq!(all["catalog"]["policy"], "allProperties");
    assert_eq!(all["catalog"]["filteredUses"], json!([]));
    let signatures: Vec<_> = all["catalog"]["overrides"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["category"] == "character")
        .map(|r| r["signature"].clone())
        .collect();
    assert_eq!(
        signatures,
        [
            json!([["font-size", "11pt"], ["letter-spacing", "0.01em"]]),
            json!([["font-size", "11pt"], ["letter-spacing", "0.02em"]]),
            json!([["letter-spacing", "0.03em"]])
        ]
    );
    assert_eq!(
        engine.source_bytes(doc).unwrap().value,
        support::fixture("expert-style-exports")
    );
    let repeated = engine.styles(h, requested).unwrap().value;
    assert_eq!(
        set.artifacts.iter().map(|a| &a.bytes).collect::<Vec<_>>(),
        repeated
            .artifacts
            .iter()
            .map(|a| &a.bytes)
            .collect::<Vec<_>>()
    );
}

#[test]
fn refuses_to_count_ambiguous_roles_as_covered() {
    let (mut engine, _, hub) = stage_version("hub-final", 6_000_000, "1.0");
    let rule = json!({"selector":".Shared","operation":{"delete":false}});
    let set = engine
        .styles(hub, request(&["coverageReport"], Some(json!([rule]))))
        .unwrap()
        .value;
    let report: Value = serde_json::from_slice(&set.artifacts[0].bytes).unwrap();
    assert_eq!(report["covered"], json!([]));
    assert_eq!(report["uncovered"], json!([]));
    assert_eq!(report["unusedSelectors"], json!([]));
    let ambiguous = report["ambiguities"].as_array().unwrap();
    assert_eq!(ambiguous.len(), 2);
    for usage in ambiguous {
        assert_eq!(usage["role"], "Shared");
        assert_eq!(usage["conflictingRole"], "Shared");
        assert_eq!(usage["proposedRule"], rule);
        assert_eq!(
            usage["sourceStyles"],
            json!([
                {"category":"paragraph","nativeId":"ParagraphStyle/Shared"},
                {"category":"character","nativeId":"CharacterStyle/Shared"}
            ])
        );
    }
}

#[test]
fn enforces_the_combined_artifact_budget_and_preserves_the_hub() {
    let (mut engine, doc, hub) = stage("expert-style-exports", 32_000);
    let mapping = json!([{
        "selector": ".Accent2.character-override-1",
        "operation": {"attrs":{"data-value":"x".repeat(26_000)}}
    }]);
    let report = engine
        .styles(hub, request(&["coverageReport"], Some(mapping.clone())))
        .unwrap()
        .value;
    let ods = engine.styles(hub, request(&["ods"], None)).unwrap().value;
    assert!(report.artifacts[0].bytes.len() + ods.artifacts[0].bytes.len() > 32_000);
    let both = request(&["ods", "coverageReport"], Some(mapping));
    let error = engine.styles(hub, both).unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(error.diagnostic().unwrap().message, "Style artifact set");
    assert_eq!(
        engine
            .styles(hub, request(&["ods"], None))
            .unwrap()
            .value
            .artifacts[0]
            .bytes,
        ods.artifacts[0].bytes
    );
    assert_eq!(
        engine.source_bytes(doc).unwrap().value,
        support::fixture("expert-style-exports")
    );
}

#[test]
fn reports_object_overrides_and_rejects_invalid_requests_atomically() {
    let (mut engine, doc, h) = stage("media-review", 6_000_000);
    let valid_request = || request(&["coverageReport", "css", "ods"], None);
    let valid = engine.styles(h, valid_request()).unwrap().value;
    let report: Value =
        serde_json::from_slice(&artifact(&valid, ArtifactKind::CoverageReport).bytes).unwrap();
    let object = report["catalog"]["overrides"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["category"] == "object")
        .unwrap();
    assert_eq!(object["role"], "object-override-1");
    assert_eq!(object["uses"].as_array().unwrap().len(), 7);
    let docbook = engine.to_docbook(h, Default::default()).unwrap().value;
    let css = std::str::from_utf8(&artifact(&valid, ArtifactKind::Css).bytes).unwrap();
    assert_eq!(
        override_selectors(css),
        override_roles(&docbook.artifacts[0].bytes)
    );
    let ods = Ods::load(&artifact(&valid, ArtifactKind::Ods).bytes);
    assert!(!ods.sheet_names().iter().any(|s| s.contains("object")));

    for rules in [
        json!([{"selector":"img","operation":{}}]),
        json!([{"selector":".x > .y","operation":{}}]),
        json!([{"selector":".x.y","operation":{}},{"selector":".x.y","operation":{"delete":false}}]),
    ] {
        let invalid = request(&["css", "coverageReport"], Some(rules));
        assert_eq!(
            engine.styles(h, invalid).unwrap_err().code(),
            "invalid_style_mapping"
        );
    }
    for operation in [
        r#"{"delete":"false"}"#,
        r#"{"level":9007199254740992}"#,
        r#"{"surprise":false}"#,
        r#"{"delete":true,"delete":false}"#,
        r#"{"attrs":{"id":"a","id":"b"}}"#,
        r#"{"attrs":{"id":null}}"#,
    ] {
        let input = format!(
            r#"{{"profileVersion":1,"outputs":["coverageReport"],"mapping":[{{"selector":".x","operation":{operation}}}]}}"#
        );
        assert!(
            serde_json::from_str::<StyleExportRequest>(&input).is_err(),
            "{input}"
        );
    }
    for outputs in [&[][..], &["css", "css"]] {
        assert_eq!(
            engine.styles(h, request(outputs, None)).unwrap_err().code(),
            "invalid_options"
        );
    }
    assert_eq!(
        engine.source_bytes(doc).unwrap().value,
        support::fixture("media-review")
    );
    assert_eq!(
        engine.styles(h, valid_request()).unwrap().value.artifacts[0].bytes,
        valid.artifacts[0].bytes
    );
    engine.release_stage(StageRef::Hub(h)).unwrap();
    assert_eq!(
        engine.styles(h, valid_request()).unwrap_err().code(),
        "invalid_handle"
    );
}

#[test]
fn review_distinguishes_alternative_authored_and_generated_style_components() {
    let (mut e, _, h) = stage_version("style-role-components", 6_000_000, "1.0");
    let collision = json!({"selector":".Shared.paragraph-override-1","operation":{"delete":false}});
    let ordinary = json!({"selector":".Ink","operation":{"unwrap":false}});
    let set = e
        .styles(
            h,
            request(&["coverageReport"], Some(json!([collision, ordinary]))),
        )
        .unwrap()
        .value;
    let report: Value = serde_json::from_slice(&set.artifacts[0].bytes).unwrap();
    let ambiguous = report["ambiguities"].as_array().unwrap();
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0]["proposedRule"], collision);
    assert_eq!(ambiguous[0]["tag"], "para");
    assert_eq!(
        ambiguous[0]["sourceStyles"],
        json!([
            {"category":"paragraph","nativeId":"ParagraphStyle/Shared"},
            {"category":"paragraph","nativeId":"ParagraphStyle/Shared paragraph-override-1"}
        ])
    );
    assert_eq!(ambiguous[0]["generatedOverride"], true);
    assert!(
        report["covered"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["selector"] == ordinary["selector"])
    );
}
