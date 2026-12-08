mod support;
use idmlflow_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};

fn limits() -> Limits {
    serde_json::from_value(json!({"maxPackageBytes":4000000,"maxEntries":1000,
        "maxPartBytes":4000000,"maxExpandedBytes":8000000,"maxXmlDepth":256,
        "maxXmlNodes":200000,"maxXmlTextBytes":8000000,"maxMediaCacheBytes":8000,
        "maxArtifactBytes":60000000}))
    .unwrap()
}
fn open(bytes: &[u8], manifest: ResourceManifest) -> (Engine, DocumentId, CompoundId) {
    let mut e = Engine::new();
    let d = e.open(bytes, manifest, limits()).unwrap().value;
    let c = e
        .build_compound(d, CompatibilityOptions::default())
        .unwrap()
        .value;
    (e, d, c)
}
struct Parts(BTreeMap<String, Vec<u8>>);
impl Parts {
    fn read(bytes: &[u8]) -> Self {
        let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        Self(
            (0..z.len())
                .map(|i| {
                    let mut f = z.by_index(i).unwrap();
                    let mut b = Vec::new();
                    f.read_to_end(&mut b).unwrap();
                    (f.name().to_owned(), b)
                })
                .collect(),
        )
    }
    fn binary_hashes(&self) -> BTreeMap<&str, String> {
        self.0
            .iter()
            .filter(|(k, _)| !k.ends_with(".xml"))
            .map(|(k, v)| (k.as_str(), format!("{:x}", Sha256::digest(v))))
            .collect()
    }
}
fn zip_bytes(set: &ArtifactSet) -> &[u8] {
    &set.artifacts
        .iter()
        .find(|a| a.kind == ArtifactKind::Idml)
        .unwrap()
        .bytes
}
fn value(e: &Engine, s: StageRef) -> Value {
    serde_json::to_value(e.phase_document(s).unwrap().value).unwrap()
}
fn patch(doc: &Value, body: Value) -> PhasePatch {
    serde_json::from_value(
        json!({"schemaVersion":1,"stage":doc["stage"],"generation":doc["generation"],"patch":body}),
    )
    .unwrap()
}
fn content(doc: &Value) -> Value {
    doc["data"]["content"][0]["source"].clone()
}
fn set_text(doc: &Value, text: &str) -> PhasePatch {
    patch(
        doc,
        json!({"phase":"compound","edits":[{"op":"setContent","source":content(doc),"text":text}]}),
    )
}
#[test]
fn rejects_stale_patch_and_recomposes_atomically() {
    let bytes = support::fixture("modify-package");
    let (mut e, d, c) = open(&bytes, support::manifest("modify-package"));
    let stage = StageRef::Compound(c);
    let doc = value(&e, stage);
    let identity = e.modify(c, Default::default()).unwrap().value;
    let input = Parts::read(&bytes);
    let output = Parts::read(zip_bytes(&identity));
    assert_eq!(output.binary_hashes(), input.binary_hashes());
    assert_eq!(
        output.0.keys().collect::<Vec<_>>(),
        input.0.keys().collect::<Vec<_>>()
    );
    assert_eq!(output.0["Stories/Book.xml"], input.0["Stories/Book.xml"]);
    let design = std::str::from_utf8(&output.0["designmap.xml"]).unwrap();
    assert!(design.contains("src=\"Stories/Book.xml\"") && !design.contains("xml:base"));
    assert!(design.contains("LinkResourceURI=\"Links/picture.bin\""));
    let broken = patch(
        &doc,
        json!({"phase":"compound","edits":[{"op":"setPartReference","source":doc["data"]["references"][0]["source"],"src":"missing.xml"}]}),
    );
    assert!(e.apply_phase_patch(stage, broken).is_err());
    let orphan = patch(
        &doc,
        json!({"phase":"compound","edits":[{"op":"setPartReference","source":doc["data"]["references"][0]["source"],"src":"Other.xml"}]}),
    );
    assert_eq!(
        e.apply_phase_patch(stage, orphan).unwrap_err().code(),
        "broken_phase_reference"
    );
    let next = e
        .apply_phase_patch(stage, set_text(&doc, "owned & changed"))
        .unwrap()
        .value;
    let stale = e
        .apply_phase_patch(next, set_text(&doc, "wrong"))
        .unwrap_err();
    assert_eq!(stale.code(), "stale_generation");
    assert_eq!(
        e.apply_phase_patch(stage, set_text(&doc, "wrong"))
            .unwrap_err()
            .code(),
        "stale_generation"
    );
    let StageRef::Compound(new) = next else {
        panic!()
    };
    let sorted = e
        .build_sorted(new, CompatibilityOptions::default())
        .unwrap()
        .value;
    let request = serde_json::from_value(json!({"outputs":["sortedXml"]})).unwrap();
    let sorted = e
        .artifacts(StageRef::Sorted(sorted), request)
        .unwrap()
        .value;
    assert!(String::from_utf8_lossy(&sorted.artifacts[0].bytes).contains("owned &amp; changed"));
    let out = e
        .modify(
            new,
            serde_json::from_value(
                json!({"export":{"disableImages":true,"outputDirectory":"proof.out/"}}),
            )
            .unwrap(),
        )
        .unwrap()
        .value;
    let changed = Parts::read(zip_bytes(&out));
    assert_eq!(changed.binary_hashes(), input.binary_hashes());
    let story = String::from_utf8_lossy(&changed.0["Stories/Book.xml"]);
    assert!(
        story.contains("owned &amp; changed")
            && story.contains("<!--keep-->")
            && !story.contains("LinkResourceURI")
    );
    assert!(
        out.artifacts
            .iter()
            .any(|a| a.kind == ArtifactKind::ModifyReport
                && String::from_utf8_lossy(&a.bytes).contains("proof.out/Stories/Book.xml"))
    );
    assert_eq!(e.source_bytes(d).unwrap().value, bytes);
    assert_eq!(
        e.modify(c, Default::default()).unwrap().value.artifacts[0].bytes,
        identity.artifacts[0].bytes
    );
    e.release_stage(stage).unwrap();
    assert!(e.phase_document(next).is_err());
}
struct ImportText;
impl RustTransform for ImportText {
    fn name(&self) -> &str {
        "import-text"
    }
    fn version(&self) -> &str {
        "1"
    }
    fn transform(
        &self,
        cx: &mut TransformContext<'_>,
        parameters: &TransformParameters,
    ) -> Result<Vec<CompoundEdit>, EngineError> {
        cx.emit("trace.txt", b"staged".to_vec())?;
        let source = cx.additional_source("replacement")?;
        let text = source
            .nodes
            .iter()
            .find_map(|n| match &n.kind {
                XmlNodeKind::Text { value } => Some(value.clone()),
                _ => None,
            })
            .unwrap();
        if parameters.get("read") == Some(&TransformParameter::Boolean(true)) {
            assert_eq!(cx.resource(&ResourceId("external".into()))?, b"abc");
        }
        Ok(vec![CompoundEdit::SetContent {
            source: cx.content()[0].source.clone(),
            text,
        }])
    }
}
#[test]
fn additional_source_and_late_need_publish_only_after_replay() {
    let bytes = support::fixture("modify-package");
    let (mut e, d, c) = open(
        &bytes,
        serde_json::from_value(
            json!([{"resourceId":"external","relativePath":"Links/a","byteLength":3}]),
        )
        .unwrap(),
    );
    e.register_transform(ImportText).unwrap();
    assert!(e.register_transform(ImportText).is_err());
    let request:ModifyRequest=serde_json::from_value(json!({"sources":[{"name":"replacement","xml":"<data>Supplied</data>"}],"transforms":[{"name":"import-text","version":"1","parameters":{"read":true}}]})).unwrap();
    let needs = e
        .resource_requirements(
            StageRef::Compound(c),
            OperationSpec::Modify {
                request: request.clone(),
            },
        )
        .unwrap()
        .value;
    assert_eq!(needs[0].resource_id.0, "external");
    assert_eq!(
        e.modify(c, request.clone()).unwrap_err().code(),
        "resource_required"
    );
    assert_eq!(e.source_bytes(d).unwrap().value, bytes);
    e.supply_resource(
        d,
        SuppliedResource {
            generation: d.resource_generation(),
            resource_id: ResourceId("external".into()),
            byte_length: 3.try_into().unwrap(),
            bytes: b"abc".to_vec(),
        },
    )
    .unwrap();
    let set = e.modify(c, request).unwrap().value;
    assert_eq!(
        set.artifacts
            .iter()
            .filter(|a| a.name == "trace.txt")
            .count(),
        1
    );
    assert!(
        String::from_utf8_lossy(&Parts::read(zip_bytes(&set)).0["Stories/Book.xml"])
            .contains("Supplied")
    );
}
#[test]
fn phase_extensions_feed_the_next_native_operation() {
    let bytes = support::fixture("editorial-selection");
    let (mut e, d, c) = open(&bytes, vec![]);
    let opts = CompatibilityOptions {
        entrypoint: "P001".into(),
        ..Default::default()
    };
    let compound = value(&e, StageRef::Compound(c));
    let objects = compound["data"]["beforeWorkspaceFilter"]["objects"]
        .as_array()
        .unwrap();
    let workspace = patch(
        &compound,
        json!({"phase":"compound","workspace":[{"source":objects[0]["source"],"onWorkspace":true}]}),
    );
    let StageRef::Compound(patched) = e
        .apply_phase_patch(StageRef::Compound(c), workspace)
        .unwrap()
        .value
    else {
        panic!()
    };
    let s = e.build_sorted(patched, opts.clone()).unwrap().value;
    assert!(
        e.resolved_source(s)
            .unwrap()
            .value
            .workspace
            .objects
            .iter()
            .any(|o| o.decision == Some(true))
    );
    let sorted = value(&e, StageRef::Sorted(s));
    let StageRef::Sorted(s2) = e
        .apply_phase_patch(
            StageRef::Sorted(s),
            patch(
                &sorted,
                json!({"phase":"sorted","options":opts,"workspace":[]}),
            ),
        )
        .unwrap()
        .value
    else {
        panic!()
    };
    let t = e.to_tagged(s2, opts.clone()).unwrap().value;
    let tagged = value(&e, StageRef::Tagged(t));
    let node = tagged["data"]["document"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| !n["name"].is_null())
        .unwrap();
    let StageRef::Tagged(t2)=e.apply_phase_patch(StageRef::Tagged(t),patch(&tagged,json!({"phase":"tagged","attributes":[{"node":node,"attribute":"lang","value":"fr"}]}))).unwrap().value else {panic!()};
    let req = serde_json::from_value(json!({"outputs":["taggedXml"]})).unwrap();
    assert!(
        String::from_utf8_lossy(
            &e.artifacts(StageRef::Tagged(t2), req)
                .unwrap()
                .value
                .artifacts[0]
                .bytes
        )
        .contains("xml:lang=\"fr\"")
    );
    let h = e.to_hub(t2, opts).unwrap().value;
    let hub = value(&e, StageRef::Hub(h));
    let StageRef::Hub(h2) = e
        .apply_phase_patch(
            StageRef::Hub(h),
            patch(&hub, json!({"phase":"hub","language":"fr-CH"})),
        )
        .unwrap()
        .value
    else {
        panic!()
    };
    assert!(
        String::from_utf8_lossy(&e.hub_document(h2).unwrap().value.xml)
            .contains("xml:lang=\"fr-CH\"")
    );
    let ed = e.build_editorial(d, Default::default()).unwrap().value;
    let editorial = value(&e, StageRef::Editorial(ed));
    let para = &editorial["data"]["document"]["paragraphs"][0];
    let key = e
        .editorial_document(ed)
        .unwrap()
        .value
        .styles
        .iter()
        .map(|s| &s.key)
        .find(|k| {
            k.category == StyleCategory::Paragraph
                && Some(*k)
                    != e.editorial_document(ed).unwrap().value.paragraphs[0]
                        .style
                        .as_ref()
        })
        .unwrap()
        .clone();
    let StageRef::Editorial(ed2)=e.apply_phase_patch(StageRef::Editorial(ed),patch(&editorial,json!({"phase":"editorial","paragraphStyles":[{"placement":para["placement"],"source":para["source"],"style":key}]}))).unwrap().value else {panic!()};
    assert_eq!(
        e.editorial_document(ed2).unwrap().value.paragraphs[0]
            .style
            .as_ref(),
        Some(&key)
    );
    assert_ne!(
        e.editorial_document(ed).unwrap().value.paragraphs[0]
            .style
            .as_ref(),
        Some(&key)
    );
    let rules: Vec<_> = e
        .editorial_document(ed2)
        .unwrap()
        .value
        .styles
        .iter()
        .map(|s| {
            json!({
                "source":{"category":s.key.category,"groupPath":s.group_path,"name":s.name},
                "target":{"kind":if s.key==key{"Header"}else{"Neutral"}}
            })
        })
        .map(|mut rule| {
            if rule["target"]["kind"] == "Header" {
                rule["target"]["level"] = 1.into()
            }
            rule
        })
        .collect();
    let mapped = e
        .apply_mapping(ed2, serde_json::from_value(json!({"rules":rules})).unwrap())
        .unwrap()
        .value;
    assert_eq!(e.mapped_document(mapped).unwrap().value.editorial, ed2);
}

#[test]
fn real_indesign_source_recomposes_with_one_changed_story_and_identical_assets() {
    let bytes = include_bytes!("../../../../tests/fixtures/native/native-thin-space.idml");
    let (mut e, d, c) = open(bytes, vec![]);
    let original = Parts(
        e.package_metadata(d)
            .unwrap()
            .value
            .parts
            .iter()
            .filter(|(_, m)| !m.directory)
            .map(|(name, _)| (name.clone(), e.source_part(d, name).unwrap().value.to_vec()))
            .collect(),
    );
    let stage = StageRef::Compound(c);
    let doc = value(&e, stage);
    let field = doc["data"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["source"]["part"] == "Stories/Story_udf.xml")
        .unwrap();
    assert_eq!(field["text"], "mot\u{2009};\u{00AD}");
    let identity = e.modify(c, Default::default()).unwrap().value;
    assert_eq!(Parts::read(zip_bytes(&identity)).0, original.0);
    let StageRef::Compound(changed)=e.apply_phase_patch(stage,patch(&doc,json!({"phase":"compound","edits":[{"op":"setContent","source":field["source"],"text":"C16 modified story"}]}))).unwrap().value else{panic!()};
    let modified = e.modify(changed, Default::default()).unwrap().value;
    let parts = Parts::read(zip_bytes(&modified));
    assert_eq!(
        parts.0.keys().collect::<Vec<_>>(),
        original.0.keys().collect::<Vec<_>>()
    );
    for (path, part) in &parts.0 {
        if path == "Stories/Story_udf.xml" {
            assert!(String::from_utf8_lossy(part).contains("<Content>C16 modified story</Content>"))
        } else {
            assert_eq!(part, &original.0[path], "{path}")
        }
    }
    let app: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/native/recompose.json"
    ))
    .unwrap();
    for (name, data) in [
        ("identity.idml", zip_bytes(&identity)),
        ("modified.idml", zip_bytes(&modified)),
    ] {
        assert_eq!(
            format!("{:x}", Sha256::digest(data)),
            app[name],
            "Bytes qualified in the application"
        );
    }
}

#[test]
fn refuses_out_of_budget_outputs_and_unauthorized_resources() {
    let (mut e, _, c) = open(&support::fixture("modify-package"), vec![]);
    e.register_transform(ImportText).unwrap();
    let request:ModifyRequest=serde_json::from_value(json!({"sources":[{"name":"replacement","xml":"<data>x</data>"}],"transforms":[{"name":"import-text","version":"1","parameters":{"read":true}}]})).unwrap();
    assert_eq!(
        e.modify(c, request).unwrap_err().code(),
        "invalid_extension"
    );
    let mut small = support::test_limits();
    small.max_artifact_bytes = 512.try_into().unwrap();
    let mut e = Engine::new();
    let bytes = support::fixture("modify-package");
    let d = e.open(&bytes, vec![], small).unwrap().value;
    let c = e.build_compound(d, Default::default()).unwrap().value;
    assert_eq!(
        e.modify(c, Default::default()).unwrap_err().code(),
        "limit_exceeded"
    );
    assert_eq!(e.source_bytes(d).unwrap().value, bytes);
}
#[test]
fn modify_profile_exposes_unfiltered_workspace_and_bound_native_xml() {
    let bytes = support::fixture("modify-package");
    let (mut e, d, _) = open(&bytes, vec![]);
    let c = e
        .build_compound(
            d,
            CompatibilityOptions {
                entrypoint: "P007".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let phase = value(&e, StageRef::Compound(c));
    assert!(
        phase["data"]["parts"]["Stories/Book.xml"]["nodes"]
            .as_array()
            .unwrap()
            .len()
            > 3
    );
    assert!(
        phase["data"]["beforeWorkspaceFilter"]["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["source"]["nativeId"] == "box")
    );
}

struct Append;
impl RustTransform for Append {
    fn name(&self) -> &str {
        "append"
    }
    fn version(&self) -> &str {
        "2"
    }
    fn transform(
        &self,
        cx: &mut TransformContext<'_>,
        params: &TransformParameters,
    ) -> Result<Vec<CompoundEdit>, EngineError> {
        let Some(TransformParameter::Text(suffix)) = params.get("suffix") else {
            cx.emit("abandoned.bin", vec![1, 2, 3])?;
            return Err(TransformContext::reject("Missing suffix"));
        };
        let field = &cx.content()[0];
        Ok(vec![CompoundEdit::SetContent {
            source: field.source.clone(),
            text: format!("{}{}", field.text, suffix),
        }])
    }
}
#[test]
fn ordered_versioned_transforms_roll_back_edits_and_secondary_outputs_on_failure() {
    let (mut e, _, c) = open(&support::fixture("modify-package"), vec![]);
    e.register_transform(Append).unwrap();
    let call = |params: Value| json!({"name":"append","version":"2","parameters":params});
    let first = call(json!({"suffix":" A"}));
    let mut req: ModifyRequest =
        serde_json::from_value(json!({"transforms":[first,call(json!({}))]})).unwrap();
    assert_eq!(
        e.modify(c, req.clone()).unwrap_err().code(),
        "invalid_extension"
    );
    req.transforms[1]
        .parameters
        .insert("suffix".into(), TransformParameter::Text(" B".into()));
    let out = e.modify(c, req).unwrap().value;
    let result = Parts::read(zip_bytes(&out));
    assert!(String::from_utf8_lossy(&result.0["Stories/Book.xml"]).contains("Hello A B"));
    assert_eq!(out.artifacts.len(), 2);
    let report: Value = serde_json::from_slice(&out.artifacts[1].bytes).unwrap();
    assert_eq!(
        report["transforms"],
        json!([first, call(json!({"suffix":" B"}))])
    );
}
#[test]
fn rust_workspace_predicate_compiles_the_same_optional_source_decisions() {
    let (e, _, c) = open(&support::fixture("modify-package"), vec![]);
    let boundary = e
        .before_workspace_filter(c, Default::default())
        .unwrap()
        .value;
    let policy = boundary
        .policy_with(|o| (o.source.native_id.as_deref() == Some("box")).then_some(false))
        .unwrap();
    assert_eq!(policy.decisions.len(), 1);
    assert!(!policy.decisions[0].on_workspace);
    assert_eq!(policy.generation, boundary.generation);
}

#[test]
fn p007_image_option_can_be_inherited_or_explicitly_overridden() {
    let (mut e, d, _) = open(&support::fixture("modify-package"), vec![]);
    let c = e
        .build_compound(
            d,
            CompatibilityOptions {
                entrypoint: "P007".into(),
                overrides: [("disable-images".into(), true.into())].into(),
            },
        )
        .unwrap()
        .value;
    for (req, expected) in [
        (json!({}), false),
        (json!({"export":{"disableImages":false}}), true),
    ] {
        let set = e
            .modify(c, serde_json::from_value(req).unwrap())
            .unwrap()
            .value;
        let result = Parts::read(zip_bytes(&set));
        assert_eq!(
            String::from_utf8_lossy(&result.0["Stories/Book.xml"]).contains("LinkResourceURI"),
            expected
        );
    }
}

fn modified_fixture(change: impl FnOnce(&mut BTreeMap<String, Vec<u8>>, &mut String)) -> Vec<u8> {
    use std::io::Write;
    let mut parts = Parts::read(&support::fixture("modify-package")).0;
    let mut design = String::from_utf8(parts.remove("designmap.xml").unwrap()).unwrap();
    change(&mut parts, &mut design);
    parts.insert("designmap.xml".into(), design.into_bytes());
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn spread_fixture(repeat: bool, unresolved_layer: bool) -> Vec<u8> {
    modified_fixture(|parts, design| {
        let start = design.find("<p:Spread>").unwrap();
        let end = design.find("</p:Spread>").unwrap() + "</p:Spread>".len();
        let spread = design[start..end].replace(
            "<p:Spread>",
            r#"<p:Spread xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">"#,
        );
        let spread = if unresolved_layer {
            spread.replace(r#"Self="box""#, r#"Self="box" ItemLayer="missing-layer""#)
        } else {
            spread
        };
        parts.insert("Spreads/Spread.xml".into(), spread.clone().into_bytes());
        parts.insert("Spreads/Final.xml".into(), spread.clone().into_bytes());
        parts.insert("Spreads/Copy.xml".into(), spread.into_bytes());
        design.replace_range(
            start..end,
            &r#"<p:Spread src="Spreads/Spread.xml"/>"#.repeat(if repeat { 2 } else { 1 }),
        );
    })
}
fn python_result(script: &str, bytes: &[u8]) -> Value {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut process = Command::new("python3")
        .args(["-I", "-S", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    process.stdin.take().unwrap().write_all(bytes).unwrap();
    let out = process.wait_with_output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn export_preserves_effective_foreign_and_native_uri_targets() {
    // An independent URI resolver evaluates each identity export again at its eventual location.
    let targets = r#"
import io,json,sys,zipfile,urllib.parse as u,xml.etree.ElementTree as E
root=E.fromstring(zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read())).read('designmap.xml'))
found=[]
def walk(n,base):
    base=u.urljoin(base,n.get('{http://www.w3.org/XML/1998/namespace}base',''))
    for key in ['LinkResourceURI','{http://www.w3.org/1999/xlink}href','{urn:foreign}resource','src']:
        if key in n.attrib: found.append(u.urljoin(base,n.attrib[key]))
    for child in n: walk(child,base)
walk(root,'https://host.invalid/library/book/designmap.xml')
print(json.dumps(found))
"#;
    for (base, child) in [
        (
            "Links/",
            r#"<Link Self="based" LinkResourceURI="picture.bin?time=12:30#x"/>"#,
        ),
        (
            "Links/",
            r#"<Link LinkResourceURI="../../outside/picture.bin"/>"#,
        ),
        (
            "Links/",
            r##"<Link LinkResourceURI="?v=1"/><Link LinkResourceURI="#fragment"/><Link LinkResourceURI="//cdn.example/image"/><Link LinkResourceURI="urn:uuid:abc"/>"##,
        ),
        (
            "https://assets.example/books/",
            r#"<Link LinkResourceURI="picture.bin"/>"#,
        ),
        (
            "../../outside/file.xml?edition=2",
            r##"<Link LinkResourceURI="#preview"/>"##,
        ),
        (
            "Links/",
            r#"<Link xml:base="../Pictures/" LinkResourceURI="nested.png"/><p:Story xml:base="../Stories/" src="Book.xml"/>"#,
        ),
        (
            "Links/",
            r#"<f:node xmlns:f="urn:foreign" xmlns:xlink="http://www.w3.org/1999/xlink" xlink:href="picture.bin" f:resource="unknown.bin"><f:child xml:base="../Extras/" xlink:href="data.xml"/></f:node>"#,
        ),
    ] {
        let input = modified_fixture(|_, design| {
            let start = design.find("<Image ").unwrap();
            let end = design.find("</Image>").unwrap() + "</Image>".len();
            design.replace_range(
                start..end,
                &format!(r#"<Image xml:base="{base}">{child}</Image>"#),
            );
        });
        let (mut e, _, c) = open(&input, vec![]);
        let out = e.modify(c, ModifyRequest::default()).unwrap().value;
        assert_eq!(
            python_result(targets, zip_bytes(&out)),
            python_result(targets, &input),
            "{base} {child}"
        );
    }
}
#[test]
fn manifest_uri_encodes_directory_and_member_as_paths() {
    let input = modified_fixture(|parts, _| {
        parts.insert("Links/é%#?.bin".into(), vec![1]);
    });
    let (mut e, _, c) = open(&input, vec![]);
    let mut req = ModifyRequest::default();
    req.export.output_directory = "proof#2/édition? 3%/".into();
    let out = e.modify(c, req).unwrap().value;
    let entries = python_result(
        r#"
import sys,json,urllib.parse as u
files=json.load(sys.stdin)['files']
def resolved(row):
    uri=u.urlsplit(u.urljoin('https://example.org/',row['href']))
    assert not uri.query and not uri.fragment
    return u.unquote(uri.path[1:])
print(json.dumps({f['name']:resolved(f) for f in files}))
"#,
        &out.artifacts[1].bytes,
    );
    assert_eq!(
        entries["Links/é%#?.bin"],
        "proof#2/édition? 3%/Links/é%#?.bin"
    );
    assert_eq!(entries["mimetype"], "proof#2/édition? 3%/mimetype");
}
#[test]
fn identical_redirects_keep_geometry_warnings_and_resolved_relationships() {
    let (mut e, _, c) = open(&spread_fixture(false, false), vec![]);
    let st = StageRef::Compound(c);
    let doc = value(&e, st);
    let reference = doc["data"]["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["src"] == "Spreads/Spread.xml")
        .unwrap();
    let edits =
        json!([{"op":"setPartReference","source":reference["source"],"src":"Spreads/Copy.xml"}]);
    let StageRef::Compound(next) = e
        .apply_phase_patch(st, patch(&doc, json!({"phase":"compound","edits":edits})))
        .unwrap()
        .value
    else {
        panic!()
    };
    let sorted = e.build_sorted(next, Default::default()).unwrap();
    assert!(
        sorted
            .diagnostics
            .iter()
            .any(|d| d.code == "workspace_geometry_fallback"
                && d.part.as_deref() == Some("Spreads/Copy.xml"))
    );
    assert!(
        e.resolved_source(sorted.value)
            .unwrap()
            .value
            .frames
            .iter()
            .all(|f| f.story.is_some())
    );
}
#[test]
fn retargeting_cannot_introduce_an_ambiguous_unplaced_story_identity() {
    let input = modified_fixture(|_, design| {
        *design = design.replace(r#"ParentStory="book""#, "").replace(
            "</Document>",
            r#"<p:Story src="Stories/Other.xml"/></Document>"#,
        );
    });
    let (mut e, _, c) = open(&input, vec![]);
    let st = StageRef::Compound(c);
    let doc = value(&e, st);
    let source = &doc["data"]["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["src"] == "Stories/Other.xml")
        .unwrap()["source"];
    let edits = |src: &str| json!({"phase":"compound","edits":[{"op":"setPartReference","source":source,"src":src}]});
    assert_eq!(
        e.apply_phase_patch(st, patch(&doc, edits("Stories/Book.xml")))
            .err()
            .map(|e| e.code().to_owned()),
        Some("broken_phase_reference".into())
    );
    assert!(
        e.apply_phase_patch(st, patch(&doc, edits("Stories/Other.xml")))
            .is_ok()
    );
}
#[test]
fn chained_identical_redirects_preserve_preexisting_missing_references() {
    let (mut e, _, c) = open(&spread_fixture(false, true), vec![]);
    let st = StageRef::Compound(c);
    let doc = value(&e, st);
    let source = &doc["data"]["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["src"] == "Spreads/Spread.xml")
        .unwrap()["source"];
    let edits = ["Spreads/Copy.xml", "Spreads/Final.xml"]
        .map(|src| json!({"op":"setPartReference","source":source,"src":src}));
    let StageRef::Compound(next) = e
        .apply_phase_patch(st, patch(&doc, json!({"phase":"compound","edits":edits})))
        .unwrap()
        .value
    else {
        panic!()
    };
    let sorted = e.build_sorted(next, Default::default()).unwrap().value;
    let resolved = e.resolved_source(sorted).unwrap().value;
    assert!(
        resolved
            .frames
            .iter()
            .any(|f| f.layer.is_none() && f.story.is_some())
    );
}
#[test]
fn repeated_physical_workspace_objects_share_one_decision() {
    let (mut e, _, c) = open(&spread_fixture(true, false), vec![]);
    let b = e
        .before_workspace_filter(c, Default::default())
        .unwrap()
        .value;
    assert_eq!(
        b.objects
            .iter()
            .filter(|o| o.source.native_id.as_deref() == Some("box"))
            .count(),
        2
    );
    let policy = b
        .policy_with(|o| (o.source.native_id.as_deref() == Some("box")).then_some(true))
        .unwrap();
    assert_eq!(policy.decisions.len(), 1);
    let mut first = true;
    let conflict = b
        .policy_with(|o| {
            if o.source.native_id.as_deref() == Some("box") {
                let answer = first;
                first = false;
                Some(answer)
            } else {
                None
            }
        })
        .unwrap_err();
    assert_eq!(conflict.code(), "conflicting_workspace_decision");
    let mut first = true;
    let abstain = b
        .policy_with(|o| {
            if o.source.native_id.as_deref() == Some("box") && first {
                first = false;
                Some(true)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(abstain.decisions.len(), 1);
    let sorted = e
        .build_sorted_with_workspace(c, Default::default(), &policy)
        .unwrap()
        .value;
    assert_eq!(
        e.resolved_source(sorted)
            .unwrap()
            .value
            .workspace
            .objects
            .iter()
            .filter(|o| o.decision == Some(true))
            .count(),
        2
    );
}
struct EmitNames {
    character: &'static str,
    width: usize,
    count: usize,
}
impl RustTransform for EmitNames {
    fn name(&self) -> &str {
        "emit-names"
    }
    fn version(&self) -> &str {
        "1"
    }
    fn transform(
        &self,
        cx: &mut TransformContext<'_>,
        _: &TransformParameters,
    ) -> Result<Vec<CompoundEdit>, EngineError> {
        for i in 0..self.count {
            cx.emit(
                &format!("{}-{i}", self.character.repeat(self.width)),
                vec![],
            )?
        }
        Ok(vec![])
    }
}
#[test]
fn limits_individual_and_aggregate_secondary_names_even_for_empty_files() {
    let input = support::fixture("modify-package");
    for (character, width, count, ok) in [
        ("a", 11, 4, true),
        ("a", 1_000_000, 1, false),
        ("a", 5_000, 12, false),
        ("a", 1, 800, false),
        ("\"", 35_000, 1, false),
    ] {
        let mut e = Engine::new();
        let mut l = limits();
        l.max_artifact_bytes = 60000.try_into().unwrap();
        let doc = e.open(&input, vec![], l).unwrap().value;
        let c = e.build_compound(doc, Default::default()).unwrap().value;
        e.register_transform(EmitNames {
            character,
            width,
            count,
        })
        .unwrap();
        let r = e.modify(
            c,
            serde_json::from_value(json!({"transforms":[{"name":"emit-names","version":"1"}]}))
                .unwrap(),
        );
        if ok {
            assert_eq!(r.unwrap().value.artifacts.len(), count + 2)
        } else {
            assert_eq!(
                r.err().map(|e| e.code().to_owned()),
                Some("limit_exceeded".into())
            )
        }
        assert_eq!(e.source_bytes(doc).unwrap().value, input);
    }
}
#[test]
fn hub_and_tagged_validate_language_before_consuming_patch_generation() {
    let (mut e, _, c) = open(&support::fixture("modify-package"), vec![]);
    let opts = CompatibilityOptions {
        entrypoint: "P001".into(),
        ..Default::default()
    };
    let s = e.build_sorted(c, opts.clone()).unwrap().value;
    let t = e.to_tagged(s, opts.clone()).unwrap().value;
    let h = e.to_hub(t, opts).unwrap().value;
    for st in [StageRef::Tagged(t), StageRef::Hub(h)] {
        let doc = value(&e, st);
        let node = doc["data"]["document"]["nodes"]
            .as_array()
            .and_then(|ns| ns.iter().position(|n| !n["name"].is_null()))
            .unwrap_or(0);
        let body = |lang: &str| match st {
            StageRef::Tagged(_) => {
                json!({"phase":"tagged","attributes":[{"node":node,"attribute":"lang","value":lang}]})
            }
            _ => json!({"phase":"hub","language":lang}),
        };
        for bad in ["123", "-en", "en--US", "en-abcdefghi", "a23", "en_uk"] {
            assert_eq!(
                e.apply_phase_patch(st, patch(&doc, body(bad)))
                    .err()
                    .map(|e| e.code().to_owned()),
                Some("invalid_extension".into()),
                "{bad}"
            );
        }
        let next = e
            .apply_phase_patch(st, patch(&doc, body("es-419")))
            .unwrap()
            .value;
        let next_doc = value(&e, next);
        let reset = e.apply_phase_patch(next, patch(&next_doc, body("")));
        assert_eq!(reset.is_ok(), matches!(st, StageRef::Tagged(_)));
    }
}

fn relationship_fixture(kind: &str, current: &str, candidate: &str, retry: &str) -> Vec<u8> {
    modified_fixture(|parts, design| {
        *design = design.replace(
            "</Document>",
            &format!(r#"<p:{kind} src="Resources/Current.xml"/></Document>"#),
        );
        for (member, body) in [
            ("Current", current),
            ("Candidate", candidate),
            ("Retry", retry),
        ] {
            let xml = format!(
                r#"<p:{kind} xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">{body}</p:{kind}>"#
            );
            parts.insert(format!("Resources/{member}.xml"), xml.into_bytes());
        }
    })
}

fn redirect_relationship(
    e: &mut Engine,
    c: CompoundId,
    snapshot: &Value,
    member: &str,
) -> Result<CompoundId, EngineError> {
    let inclusion = snapshot["data"]["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["src"] == "Resources/Current.xml")
        .unwrap();
    let edit = json!({"op":"setPartReference","source":inclusion["source"],"src":format!("Resources/{member}.xml")});
    let body = json!({"phase":"compound","edits":[edit]});
    let StageRef::Compound(child) = e
        .apply_phase_patch(StageRef::Compound(c), patch(snapshot, body))?
        .value
    else {
        panic!()
    };
    Ok(child)
}

#[test]
fn redirects_validate_new_unsupported_style_bases_and_keep_existing_ones() {
    let styles = |kind: &str, target: &str| {
        format!(
            r#"<RootParagraphStyleGroup><ParagraphStyle Self="ParagraphStyle/A" Name="A"/><ParagraphStyle Self="ParagraphStyle/B" Name="B"><Properties><BasedOn type="{kind}">{target}</BasedOn></Properties></ParagraphStyle></RootParagraphStyleGroup>"#
        )
    };
    let valid = styles("object", "ParagraphStyle/A");
    let invalid = styles("integer", "MissingStyle");
    let unsupported_with_existing_target = styles("integer", "ParagraphStyle/A");
    for (original, candidate, accepted) in [
        (&valid, &invalid, false),
        (&valid, &unsupported_with_existing_target, false),
        (&invalid, &invalid, true),
    ] {
        let input = relationship_fixture("Styles", original, candidate, &valid);
        let (mut e, _, c) = open(&input, vec![]);
        let snapshot = value(&e, StageRef::Compound(c));
        let result = redirect_relationship(&mut e, c, &snapshot, "Candidate");
        let child = if accepted {
            result.unwrap()
        } else {
            assert_eq!(result.unwrap_err().code(), "broken_phase_reference");
            redirect_relationship(&mut e, c, &snapshot, "Retry").unwrap()
        };
        let exported = e.modify(child, Default::default()).unwrap().value;
        let (inspector, doc, _) = open(zip_bytes(&exported), vec![]);
        let inspection = inspector.inspect(doc, Default::default()).unwrap();
        let base = inspection
            .value
            .styles
            .iter()
            .find(|s| s.key.native_id == "ParagraphStyle/B")
            .unwrap()
            .based_on
            .as_ref()
            .unwrap();
        if accepted {
            assert!(base.resolved.is_none());
            assert!(
                inspection
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "unsupported_style_reference_type"
                        && d.part.as_deref() == Some("Resources/Candidate.xml"))
            );
        } else {
            assert_eq!(
                base.resolved.as_ref().unwrap().native_id,
                "ParagraphStyle/A"
            );
        }
    }
}

#[test]
fn redirects_reject_new_see_cycles_and_preserve_reciprocal_see_also() {
    let index = |forward: &str, back: &str| {
        let edge = |kind: &str, target: &str| {
            format!(
                r#"<CrossReference CrossReferenceType="{kind}" ReferencedTopic="Topicn{target}"/>"#
            )
        };
        format!(
            r#"<Index><Topic Self="TopicnA" Name="A">{}</Topic><Topic Self="TopicnB" Name="B">{}</Topic></Index>"#,
            edge(forward, "B"),
            if back.is_empty() {
                String::new()
            } else {
                edge(back, "A")
            }
        )
    };
    let acyclic = index("See", "");
    let cyclic = index("See", "See");
    let also = index("SeeAlso", "SeeAlso");
    for (original, keep_existing) in [(&acyclic, false), (&cyclic, true)] {
        let input = relationship_fixture("Spread", original, &cyclic, &also);
        let (mut e, _, c) = open(&input, vec![]);
        let snapshot = value(&e, StageRef::Compound(c));
        let result = redirect_relationship(&mut e, c, &snapshot, "Candidate");
        let child = if keep_existing {
            result.unwrap()
        } else {
            assert_eq!(result.unwrap_err().code(), "broken_phase_reference");
            redirect_relationship(&mut e, c, &snapshot, "Retry").unwrap()
        };
        let sorted = e.build_sorted(child, Default::default()).unwrap();
        assert_eq!(
            sorted
                .diagnostics
                .iter()
                .any(|d| d.code == "index_reference_cycle"
                    && d.part.as_deref() == Some("Resources/Candidate.xml")),
            keep_existing
        );
        let graph = &e
            .resolved_source(sorted.value)
            .unwrap()
            .value
            .reference_graph;
        let usage = if keep_existing {
            ReferenceUse::See
        } else {
            ReferenceUse::SeeAlso
        };
        assert_eq!(
            graph
                .edges
                .iter()
                .filter(|edge| edge.usage == usage
                    && matches!(edge.target, ReferenceTarget::Internal { .. }))
                .count(),
            2
        );
    }
}

#[test]
fn redirects_distinguish_new_see_edges_inside_an_existing_cycle() {
    let reference = |target: &str| {
        format!(r#"<CrossReference CrossReferenceType="See" ReferencedTopic="{target}"/>"#)
    };
    let topic = |id: &str, children: String| {
        format!(r#"<Topic Self="{id}" Name="{id}">{children}</Topic>"#)
    };
    let fixed = [
        topic("A", reference("B") + &reference("C")),
        topic("B", reference("A")),
        topic("D", String::new()),
    ]
    .concat();
    let input = modified_fixture(|parts, design| {
        *design = design.replace(
            "</Document>",
            &format!(r#"<Index>{fixed}</Index><p:Spread src="Resources/Current.xml"/></Document>"#),
        );
        for (member, link) in [
            ("Current", String::new()),
            ("Candidate", reference("B")),
            ("Retry", reference("D")),
        ] {
            let c = topic("C", link);
            parts.insert(format!("Resources/{member}.xml"), format!(r#"<p:Spread xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Index>{c}</Index></p:Spread>"#).into_bytes());
        }
    });
    let (mut e, _, c) = open(&input, vec![]);
    let snapshot = value(&e, StageRef::Compound(c));
    // The existing A-B cycle still has the same closing edge in both replacements.
    assert_eq!(
        redirect_relationship(&mut e, c, &snapshot, "Candidate")
            .unwrap_err()
            .code(),
        "broken_phase_reference"
    );
    let child = redirect_relationship(&mut e, c, &snapshot, "Retry").unwrap();
    let sorted = e.build_sorted(child, Default::default()).unwrap();
    assert!(
        sorted.diagnostics.iter().any(
            |d| d.code == "index_reference_cycle" && d.part.as_deref() == Some("designmap.xml")
        )
    );
}

#[test]
fn fork_compound_preserves_variant_and_policy_without_consuming_parent() {
    let (mut e, d, c) = open(&support::fixture("modify-package"), vec![]);
    let initial = value(&e, StageRef::Compound(c));
    let object = initial["data"]["beforeWorkspaceFilter"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["source"]["nativeId"] == "box")
        .unwrap();
    let patch = patch(
        &initial,
        json!({
            "phase":"compound",
            "edits":[{"op":"setContent","source":content(&initial),"text":"caller variant"}],
            "workspace":[{"source":object["source"],"onWorkspace":false}]
        }),
    );
    let StageRef::Compound(parent) = e
        .apply_phase_patch(StageRef::Compound(c), patch)
        .unwrap()
        .value
    else {
        panic!()
    };
    let prior = e.editorial_stage_bytes(d).unwrap().value;
    let copy = e.fork_compound(parent).unwrap().value;
    let phase = value(&e, StageRef::Compound(copy));
    assert_eq!(phase["data"]["content"][0]["text"], "caller variant");
    assert_eq!(content(&phase), content(&initial));
    assert!(
        phase["data"]["beforeWorkspaceFilter"]["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["source"] == object["source"] && o["decision"] == false)
    );
    assert_ne!(copy, parent);
    e.apply_phase_patch(StageRef::Compound(copy), set_text(&phase, "transient edit"))
        .unwrap();
    e.release_stage(StageRef::Compound(copy)).unwrap();
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, prior);
    let original = value(&e, StageRef::Compound(parent));
    assert_eq!(original["data"]["content"][0]["text"], "caller variant");
    e.apply_phase_patch(
        StageRef::Compound(parent),
        set_text(&original, "still patchable"),
    )
    .unwrap();
}

#[test]
fn exhausted_fork_budget_leaves_no_partial_stage_or_charge() {
    let bytes = support::fixture("modify-package");
    let (mut control, d, c) = open(&bytes, vec![]);
    let first = control.fork_compound(c).unwrap().value;
    let charge = control.editorial_stage_bytes(d).unwrap().value;
    let mut constrained = limits();
    constrained.max_artifact_bytes = charge.get().try_into().unwrap();
    let mut engine = Engine::new();
    let document = engine.open(&bytes, vec![], constrained).unwrap().value;
    let parent = engine
        .build_compound(document, Default::default())
        .unwrap()
        .value;
    let copy = engine.fork_compound(parent).unwrap().value;
    assert_eq!(
        engine.fork_compound(parent).unwrap_err().code(),
        "limit_exceeded"
    );
    assert_eq!(
        engine.editorial_stage_bytes(document).unwrap().value,
        charge
    );
    engine.release_stage(StageRef::Compound(copy)).unwrap();
    let retry = engine.fork_compound(parent).unwrap().value;
    assert!(engine.compound_document(retry).is_ok());
    assert!(control.compound_document(first).is_ok());
}

#[test]
fn stored_workspace_policy_preserves_explicit_decisions_and_stage_identity() {
    let (mut e, _, c) = open(&support::fixture("modify-package"), vec![]);
    let initial = e.compound_workspace_policy(c).unwrap().value;
    assert_eq!(initial.compound, c);
    assert!(initial.decisions.is_empty());
    let stage = StageRef::Compound(c);
    let doc = value(&e, stage);
    let object = doc["data"]["beforeWorkspaceFilter"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["source"]["nativeId"] == "box")
        .unwrap();
    let decision = json!({"source":object["source"],"onWorkspace":true});
    let adopted = e
        .apply_phase_patch(
            stage,
            patch(&doc, json!({"phase":"compound","workspace":[decision]})),
        )
        .unwrap()
        .value;
    let StageRef::Compound(next) = adopted else {
        panic!()
    };
    let policy = e.compound_workspace_policy(next).unwrap().value;
    assert_eq!(policy.compound, next);
    assert_eq!(
        serde_json::to_value(&policy.decisions).unwrap(),
        json!([decision])
    );
    assert_ne!(policy.generation, initial.generation);
    assert!(
        e.compound_workspace_policy(c)
            .unwrap()
            .value
            .decisions
            .is_empty()
    );
    e.release_stage(adopted).unwrap();
    assert_eq!(
        e.compound_workspace_policy(next).unwrap_err().code(),
        "invalid_handle"
    );
}

#[test]
fn modify_native_reservation_charges_the_same_artifact_bytes_as_export() {
    let (mut e, _, c) = open(&support::fixture("modify-package"), vec![]);
    let mut set = e.modify(c, Default::default()).unwrap().value;
    let payload: usize = set
        .artifacts
        .iter_mut()
        .map(|a| std::mem::take(&mut a.bytes).len())
        .sum();
    let output_charge = payload + serde_json::to_vec(&set).unwrap().len();
    let reserved = limits().max_artifact_bytes.get() - output_charge as u64;
    let req = |n: u64| ModifyRequest {
        reserved_artifact_bytes: Some(n.try_into().unwrap()),
        ..Default::default()
    };
    assert!(e.modify(c, req(reserved)).is_ok());
    assert_eq!(
        e.modify(c, req(reserved + 1)).unwrap_err().code(),
        "limit_exceeded"
    );
    assert!(e.modify(c, Default::default()).is_ok());
}
