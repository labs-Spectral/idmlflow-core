#[allow(dead_code)]
mod support;

use idmlflow_core::math::decode_wmf_mtef;
use support::test_limits;
use xml::reader::{ParserConfig, XmlEvent};

const V3: &[u8] = include_bytes!("../../../../tests/fixtures/synthetic/math/records3.wmf");
const V5: &[u8] = include_bytes!("../../../../tests/fixtures/synthetic/math/records5.wmf");

fn tree(xml: &str) -> Vec<XmlEvent> {
    let mut events = ParserConfig::new()
        .ignore_comments(false)
        .create_reader(xml.as_bytes())
        .into_iter()
        .map(Result::unwrap)
        .peekable();
    let mut tree = Vec::new();
    while let Some(event) = events.next() {
        match event {
            XmlEvent::StartDocument { .. } => continue,
            XmlEvent::Whitespace(_) => {
                // MTEF records have child elements; a scalar's entire value can be whitespace.
                let is_leaf = matches!(tree.last(), Some(XmlEvent::StartElement { .. }))
                    && matches!(events.peek(), Some(XmlEvent::EndElement { .. }));
                if !is_leaf {
                    continue;
                }
            }
            _ => {}
        }
        tree.push(event);
    }
    tree
}

fn comment(payload: &[u8]) -> Vec<u8> {
    let mut bytes = b"MathTypeUU".to_vec();
    bytes.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

#[test]
fn decodes_called_wmf_mtef_pipeline_and_preserves_math_spaces() {
    let result = idmlflow_core::math::convert_equation(equation_input(V3), &[], Default::default())
        .unwrap()
        .value;
    assert_eq!(
        result.mathml,
        include_str!("../../../../tests/fixtures/synthetic/math/records3.mathml")
    );
    assert_eq!(result.display, idmlflow_core::MathDisplay::Inline);
    let mut limits = test_limits();
    limits.max_xml_nodes = 2048.try_into().unwrap();
    for (wmf, expected) in [
        (
            V3,
            include_str!("../../../../tests/fixtures/synthetic/math/records3.xml"),
        ),
        (
            V5,
            include_str!("../../../../tests/fixtures/synthetic/math/records5.xml"),
        ),
    ] {
        let decoded = decode_wmf_mtef(wmf, &limits).expect("supported WMF MTEF tree");
        assert_eq!(tree(&decoded), tree(expected));
    }
    assert_eq!(
        decode_wmf_mtef(&comment(&[3, 1, 1, 3, 0, 2, 0x81, 0x09]), &limits)
            .unwrap_err()
            .code(),
        "truncated_mtef"
    );
}

#[test]
fn rejects_missing_split_truncated_and_unsupported_inputs() {
    for (input, code) in [
        (vec![1, 2, 3], "missing_mtef"),
        (
            b"AppsMFCC\x01\x00\x04\x00\x00\x00\x03\x00\x00x\x00".to_vec(),
            "split_mtef",
        ),
        (b"MathTypeUU\x01\x00x".to_vec(), "truncated_mtef"),
        (comment(&[4, 0, 0, 0, 0, 0]), "unsupported_mtef_version"),
        (
            comment(&[5, 0, 0, 0, 0, 0, 0, 101]),
            "unsupported_mtef_record",
        ),
        (comment(&[3, 0, 0, 0, 0, 15]), "unsupported_mtef_record"),
        (comment(&[5, 0, 0, 0, 0, b'A']), "truncated_mtef"),
        (comment(&[3, 0, 0, 0, 0, 1, 0]), "truncated_mtef"),
    ] {
        assert_eq!(
            decode_wmf_mtef(&input, &test_limits()).unwrap_err().code(),
            code
        );
    }
}

#[test]
fn enforces_decode_budgets_and_prefers_mathtype_uu() {
    let mut both = V5.to_vec();
    both.extend(comment(&[4, 0, 0, 0, 0, 0]));
    assert_eq!(
        decode_wmf_mtef(&both, &test_limits()).unwrap_err().code(),
        "unsupported_mtef_version"
    );
    let small = comment(&[3, 1, 1, 3, 0, 1, 1, 1, 0, 0, 0, 0]);
    for field in [
        "maxPartBytes",
        "maxMediaCacheBytes",
        "maxXmlNodes",
        "maxXmlDepth",
        "maxArtifactBytes",
        "maxXmlTextBytes",
    ] {
        let mut limits = serde_json::to_value(test_limits()).unwrap();
        limits[field] = 1.into();
        assert_eq!(
            decode_wmf_mtef(&small, &serde_json::from_value(limits).unwrap())
                .unwrap_err()
                .code(),
            "limit_exceeded",
            "{field}"
        );
    }
}

#[test]
fn apps_mfcc_signature_uses_the_legacy_regex_terminator() {
    // A NUL immediately following LF cannot terminate Ruby's /.+?\x00/.
    let mut bytes =
        b"AppsMFCC\x01\x00\x06\x00\x00\x00\x06\x00\x00\x00producer\n\x00suffix\x00".to_vec();
    bytes.extend_from_slice(&[3, 1, 1, 3, 0, 0]);
    let xml = decode_wmf_mtef(&bytes, &test_limits()).unwrap();
    assert!(xml.contains("<mtef_version>3</mtef_version>"));
}

#[test]
fn binary_font_names_follow_the_pinned_jruby_text_conversion() {
    let wmf = include_bytes!("../../../../tests/fixtures/synthetic/math/names.wmf");
    let expected = include_str!("../../../../tests/fixtures/synthetic/math/names.xml");
    assert_eq!(
        tree(&decode_wmf_mtef(wmf, &test_limits()).unwrap()),
        tree(expected)
    );
}

#[test]
fn compares_whitespace_only_scalars_and_ignores_record_indentation() {
    let spaced = "<encoding_def><name> \t </name></encoding_def>";
    assert_ne!(tree(spaced), tree("<encoding_def><name/></encoding_def>"));
    assert_ne!(
        tree(spaced),
        tree("<encoding_def><name>   </name></encoding_def>")
    );
    assert_eq!(
        tree(spaced),
        tree("<encoding_def>\n  <name> \t </name>\n</encoding_def>")
    );

    let bytes = comment(b"\x05\x01\x00\x06\x01DSMT\x00\x01\x13 \t \x00\x00");
    let actual = decode_wmf_mtef(&bytes, &test_limits()).unwrap();
    let expected = format!(
        "<root><mtef><mtef_version>5</mtef_version><platform>1</platform><product>0</product>\
         <product_version>6</product_version><product_subversion>1</product_subversion>\
         <application_key>DSMT</application_key><equation_options>inline</equation_options>\
         {spaced}<end/></mtef></root>"
    );
    assert_eq!(tree(&actual), tree(&expected));
}

fn equation_input(bytes: &[u8]) -> idmlflow_core::EquationInput {
    use idmlflow_core::*;
    EquationInput {
        content: EquationContent::EmbeddedWmf(bytes.to_vec()),
        source: serde_json::from_value(serde_json::json!({"part":"Stories/Story.xml","nativeId":"formula","locator":{"line":1,"column":1,"unit":"unicodeScalar"}})).unwrap(),
        limits: serde_json::from_value(serde_json::json!({"maxPackageBytes":100000,"maxEntries":64,"maxPartBytes":100000,"maxExpandedBytes":100000,"maxXmlDepth":80,"maxXmlNodes":20000,"maxXmlTextBytes":100000,"maxMediaCacheBytes":100000,"maxArtifactBytes":4000000})).unwrap()
    }
}

#[test]
fn projects_ordered_mathml_filters_against_public_wrapper() {
    use idmlflow_core::{math::convert_equation, *};
    let maps = ["A","Ω"].map(|glyph| FontMap {
        uri: "maps/fallback.xml".into(),
        xml: format!("<symbols mathtype-name=\"Owned Font\"><symbol number=\"0061\" char=\"{glyph}\"/></symbols>"),
    });
    for (mode, qualified_mathml) in [
        (
            MathSpaceHandling::Mspace,
            include_str!("../../../../tests/fixtures/synthetic/math/called.mathml"),
        ),
        (
            MathSpaceHandling::Char,
            include_str!("../../../../tests/fixtures/synthetic/math/called-char.mathml"),
        ),
    ] {
        let result = convert_equation(
            equation_input(include_bytes!(
                "../../../../tests/fixtures/synthetic/math/called.wmf"
            )),
            &maps,
            MathOptions {
                mml_space_handling: mode,
                snapshots: MathStage::ALL.to_vec(),
                ..Default::default()
            },
        )
        .unwrap()
        .value;
        assert_eq!(result.mathml, qualified_mathml);
        assert_eq!(result.display, MathDisplay::Block);
        assert_eq!(result.snapshots.len(), 10);
    }
}

fn record_event(event: XmlEvent) -> String {
    match event {
        XmlEvent::StartElement {
            name, attributes, ..
        } => format!(
            "start {:?} {} {attributes:?}",
            name.namespace, name.local_name
        ),
        e => format!("{e:?}"),
    }
}
fn expanded_tree(xml: &str) -> Vec<String> {
    const MML: &str = "http://www.w3.org/1998/Math/MathML";
    fn qnames(value: &str, ns: &xml::namespace::Namespace) -> Vec<(String, String)> {
        value
            .split_whitespace()
            .filter_map(|token| {
                let (prefix, local) = token.split_once(':')?;
                (!local.is_empty())
                    .then(|| {
                        ns.get(prefix)
                            .map(|uri| (prefix.to_owned(), uri.to_owned()))
                    })
                    .flatten()
            })
            .collect()
    }
    struct Frame {
        foreign: bool,
        element_only: bool,
        preserve: bool,
        namespace: xml::namespace::Namespace,
    }
    let mut frames = Vec::<Frame>::new();
    let mut events = vec![];
    for event in ParserConfig::new()
        .ignore_comments(false)
        .create_reader(xml.as_bytes())
    {
        match event.unwrap() {
            XmlEvent::StartDocument { .. } => {}
            XmlEvent::StartElement {
                name,
                attributes,
                namespace,
            } => {
                let local = name.local_name.as_str();
                let foreign = frames.last().is_some_and(|f| f.foreign)
                    || name.namespace.as_deref() != Some(MML)
                    || local == "annotation-xml";
                let element_only = !foreign
                    && matches!(
                        local,
                        "math"
                            | "mrow"
                            | "mfrac"
                            | "msqrt"
                            | "mroot"
                            | "mstyle"
                            | "merror"
                            | "mpadded"
                            | "mphantom"
                            | "mfenced"
                            | "menclose"
                            | "msub"
                            | "msup"
                            | "msubsup"
                            | "munder"
                            | "mover"
                            | "munderover"
                            | "mmultiscripts"
                            | "mtable"
                            | "mtr"
                            | "mlabeledtr"
                            | "mtd"
                            | "maction"
                            | "semantics"
                    );
                let inherited = frames.last().is_some_and(|f| f.preserve);
                let preserve = match attributes
                    .iter()
                    .find(|a| {
                        a.name.namespace.as_deref() == Some("http://www.w3.org/XML/1998/namespace")
                            && a.name.local_name == "space"
                    })
                    .map(|a| a.value.as_str())
                {
                    Some("preserve") => true,
                    Some("default") => false,
                    _ => inherited,
                };
                let mut attrs = attributes
                    .into_iter()
                    .map(|a| {
                        let mut bindings = qnames(&a.value, &namespace);
                        if a.name.namespace.as_deref()
                            == Some("http://www.w3.org/2001/XMLSchema-instance")
                            && a.name.local_name == "type"
                            && !a.value.contains(':')
                        {
                            bindings.push((String::new(), namespace.get("").unwrap_or("").into()));
                        }
                        (a.name.namespace, a.name.local_name, a.value, bindings)
                    })
                    .collect::<Vec<_>>();
                attrs.sort();
                events.push(format!("start {:?} {} {attrs:?}", name.namespace, local));
                frames.push(Frame {
                    foreign,
                    element_only,
                    preserve,
                    namespace,
                });
            }
            XmlEvent::EndElement { name } => {
                frames.pop();
                events.push(format!("end {:?} {}", name.namespace, name.local_name));
            }
            XmlEvent::Whitespace(_)
                if frames.last().is_none_or(|f| f.element_only && !f.preserve) => {}
            XmlEvent::Characters(v) | XmlEvent::Whitespace(v) | XmlEvent::CData(v) => {
                events.push(format!("Characters({v})"));
                if let Some(f) = frames.last().filter(|f| f.foreign) {
                    let bindings = qnames(&v, &f.namespace);
                    if !bindings.is_empty() {
                        events.push(format!("bindings {bindings:?}"));
                    }
                }
            }
            e => events.push(format!("{e:?}")),
        }
    }
    events
}
#[test]
fn compares_all_ten_public_debug_trees() {
    use idmlflow_core::{math::convert_equation, *};
    let maps = ["A", "Ω"].map(|v| FontMap {
        uri: "maps/Owned_Font.xml".into(),
        xml: format!("<symbols><symbol number=\"0061\" char=\"{v}\"/></symbols>"),
    });
    let out = convert_equation(
        equation_input(include_bytes!(
            "../../../../tests/fixtures/synthetic/math/called.wmf"
        )),
        &maps,
        MathOptions {
            snapshots: MathStage::ALL.to_vec(),
            ..Default::default()
        },
    )
    .unwrap()
    .value;
    let names = [
        "02-mtef2xml",
        "03-color-range",
        "04-xml2mml",
        "06-map-fonts",
        "08-handle-whitespace",
        "10-operator-elements",
        "12-combine-elements",
        "13-split-elements",
        "14-repair-subsup",
        "20-clean-up",
    ];
    for ((s, stage), name) in out.snapshots.iter().zip(MathStage::ALL).zip(names) {
        assert_eq!(s.stage, stage);
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../../tests/fixtures/synthetic/math/snapshots/{name}.xml"
        ));
        let reference = std::fs::read_to_string(file).unwrap();
        if matches!(stage, MathStage::MtefXml | MathStage::ColorRange) {
            assert_eq!(
                tree(&s.xml)
                    .into_iter()
                    .map(record_event)
                    .collect::<Vec<_>>(),
                tree(&reference)
                    .into_iter()
                    .map(record_event)
                    .collect::<Vec<_>>(),
                "{name}"
            );
            continue;
        }
        let expected = expanded_tree(&reference);
        let actual = expanded_tree(&s.xml);
        for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
            assert_eq!(a, b, "{name} event {i}")
        }
        assert_eq!(actual.len(), expected.len(), "{name}");
    }
}
fn hub(
    bytes: &[u8],
    opts: idmlflow_core::CompatibilityOptions,
    maps: &[idmlflow_core::FontMap],
) -> idmlflow_core::OperationOutput<idmlflow_core::HubDraft> {
    hub_trace(bytes, opts, maps).0
}
struct RunBoundary {
    element: Option<String>,
    source_node: Option<idmlflow_core::SafeInteger>,
    parent: Option<idmlflow_core::SafeInteger>,
    text: Option<String>,
}
fn hub_trace(
    bytes: &[u8],
    opts: idmlflow_core::CompatibilityOptions,
    maps: &[idmlflow_core::FontMap],
) -> (
    idmlflow_core::OperationOutput<idmlflow_core::HubDraft>,
    Vec<RunBoundary>,
) {
    use idmlflow_core::*;
    let mut e = Engine::new();
    let limits=serde_json::from_value(serde_json::json!({"maxPackageBytes":2000000,"maxEntries":500,"maxPartBytes":4000000,"maxExpandedBytes":8000000,"maxXmlDepth":128,"maxXmlNodes":200000,"maxXmlTextBytes":4000000,"maxMediaCacheBytes":1000000,"maxArtifactBytes":80000000})).unwrap();
    let d = e.open(bytes, vec![], limits).unwrap().value;
    let c = e.build_compound(d, opts.clone()).unwrap().value;
    let s = e.build_sorted(c, opts.clone()).unwrap().value;
    let t = e.to_tagged(s, opts.clone()).unwrap().value;
    let sorted = e.resolved_source(s).unwrap().value;
    let tags = e
        .tagged_document(t)
        .unwrap()
        .value
        .nodes
        .iter()
        .map(|n| RunBoundary {
            element: n.name.as_ref().map(|q| q.local.clone()),
            source_node: n.source_node,
            parent: n.parent,
            text: n.run.as_ref().map(|r| {
                sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize]
                    .text
                    .clone()
            }),
        })
        .collect();
    (
        e.project_hub_properties_with_fontmaps(t, &opts, maps)
            .unwrap(),
        tags,
    )
}
fn opts() -> idmlflow_core::CompatibilityOptions {
    idmlflow_core::CompatibilityOptions {
        entrypoint: "P001".into(),
        overrides: [("output-items-not-on-workspace".into(), true.into())].into(),
    }
}
const MODULE: &[u8] = include_bytes!("../../../../tests/fixtures/synthetic/math/math.idml");
fn assert_module(
    (h, tags): (
        idmlflow_core::OperationOutput<idmlflow_core::HubDraft>,
        Vec<RunBoundary>,
    ),
) {
    let math = h.value.equations;
    assert_eq!(math.len(), 3);
    for (i, (eq, id)) in math.iter().zip(["formula-shape", "mt3", "mt2"]).enumerate() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../../tests/fixtures/synthetic/math/module-{}.mathml",
            i + 1
        ));
        assert_eq!(
            expanded_tree(&eq.result.mathml),
            expanded_tree(&std::fs::read_to_string(path).unwrap())
        );
        assert_eq!(eq.result.source.native_id.as_deref(), Some(id));
    }
    let expected = math[1..]
        .iter()
        .map(|e| {
            let matching = tags
                .iter()
                .enumerate()
                .filter(|(_, t)| t.parent == Some(e.tagged_node) && t.text.as_deref() == Some(" "))
                .map(|(i, _)| i as u64)
                .collect::<Vec<_>>();
            assert_eq!(matching.len(), 1);
            matching[0]
        })
        .collect::<Vec<_>>();
    assert_eq!(
        h.value
            .math_omissions
            .iter()
            .map(|v| v.get())
            .collect::<Vec<_>>(),
        expected
    );
}
#[test]
fn projects_the_three_called_module_equations_with_sources() {
    assert_module(hub_trace(MODULE, opts(), &[]))
}
fn variant(name: &str) -> Vec<u8> {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/synthetic/math/projections.py");
    let out = std::process::Command::new("python3")
        .arg("-B")
        .arg(script)
        .args(["--variant", name])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout
}
#[test]
fn honors_module_source_options_and_native_mathtools() {
    use idmlflow_core::*;
    let mut disabled = opts();
    disabled
        .overrides
        .insert("mathtype2mml".into(), "no".into());
    assert_eq!(hub(MODULE, disabled.clone(), &[]).value.equations.len(), 2);
    disabled
        .overrides
        .insert("build-MathML-from-MathTools".into(), false.into());
    assert!(
        hub(MODULE, disabled.clone(), &[])
            .value
            .equations
            .is_empty()
    );
    let existing = hub(&variant("native"), disabled, &[]).value.equations;
    assert_eq!(existing.len(), 1);
    assert_eq!(existing[0].result.source.native_id.as_deref(), Some("mt2"));
    assert_eq!(existing[0].source_kind, MathSourceKind::MathToolsProperty);
    assert_eq!(
        expanded_tree(&existing[0].result.mathml),
        expanded_tree(include_str!(
            "../../../../tests/fixtures/synthetic/math/module-3.mathml"
        ))
    );
    assert_module(hub_trace(&variant("uppercase"), opts(), &[]));
    assert_eq!(
        hub(&variant("linked"), opts(), &[]).value.equations.len(),
        2
    );
    let mut no_wmf = opts();
    no_wmf.overrides.insert("mathtype2mml".into(), "yes".into());
    let inactive = hub(MODULE, no_wmf, &[]);
    assert_eq!(inactive.value.equations.len(), 2);
    assert!(
        inactive
            .diagnostics
            .iter()
            .any(|d| d.code == "formula_error" && d.locator.is_some())
    );
    let mut no_bytes = opts();
    no_bytes
        .overrides
        .insert("process-embedded-images".into(), false.into());
    assert_eq!(hub(MODULE, no_bytes, &[]).value.equations.len(), 2);
    let map = FontMap {
        uri: "test/Owned_Font.xml".into(),
        xml: "<symbols><symbol number=\"0061\" char=\"Ж\"/></symbols>".into(),
    };
    assert!(
        hub(MODULE, opts(), &[map]).value.equations[0]
            .result
            .mathml
            .contains("Ж</mml:mi>")
    );
}

#[test]
fn converts_all_module_fontmaps_and_preserves_filter_boundaries() {
    use idmlflow_core::*;
    let input = equation_input(include_bytes!(
        "../../../../tests/fixtures/synthetic/math/filters.wmf"
    ));
    let out = math::convert_equation(
        input,
        &[],
        MathOptions {
            snapshots: vec![MathStage::MapFonts, MathStage::SplitElements],
            ..Default::default()
        },
    )
    .unwrap()
    .value;
    assert_eq!(
        out.mathml,
        include_str!("../../../../tests/fixtures/synthetic/math/filters.mathml")
    );
    assert!(
        out.snapshots[0]
            .xml
            .contains("<!--No font-map available, font-position: 0001-->")
    );
    assert!(!out.mathml.contains("No font-map available"));
    assert!(out.snapshots[1].xml.contains(">β</mi>"));
}

#[test]
fn rejects_invalid_generated_xml_and_charges_projection_expansion() {
    use idmlflow_core::*;
    let data = include_bytes!("../../../../tests/fixtures/synthetic/math/filters.wmf");
    let options = MathOptions {
        thin_width: "thin\0width".into(),
        ..Default::default()
    };
    let err = math::convert_equation(equation_input(data), &[], options)
        .expect_err("XML control in width");
    assert_eq!(err.code(), "invalid_equation");
    assert_eq!(
        err.diagnostic().unwrap().part.as_deref(),
        Some("Stories/Story.xml")
    );
    let mut input = equation_input(data);
    input.limits.max_artifact_bytes = 20000.try_into().unwrap();
    let map = FontMap {
        uri: "map/Webdings.xml".into(),
        xml: format!(
            "<symbols><symbol number=\"0021\" char=\"{}\"/></symbols>",
            " ".repeat(1500)
        ),
    };
    assert_eq!(
        math::convert_equation(
            input,
            &[map],
            MathOptions {
                em_width: "x".repeat(6000),
                standard_width: "x".repeat(400),
                ..Default::default()
            }
        )
        .unwrap_err()
        .code(),
        "limit_exceeded"
    );
}

#[test]
fn preserves_mathtools_annotations_and_the_exact_declaration_rule() {
    use idmlflow_core::*;
    let mut input = equation_input(V3);
    input.content=EquationContent::MathTools("<?xml version=\"1.0\" encoding=\"UTF-16\" standalone=\"yes\"?>\u{2028}<math xmlns=\"http://www.w3.org/1998/Math/MathML\" xmlns:a=\"urn:annotation\" display=\"block\"><semantics><mtext> \t \u{2028}</mtext><!--note--><?app p?><a:value a:k=\"a\"> z </a:value></semantics></math>".into());
    let result = math::convert_equation(input, &[], Default::default())
        .unwrap()
        .value;
    assert_eq!(result.display, MathDisplay::Inline);
    assert_eq!(
        expanded_tree(&result.mathml),
        expanded_tree(
            "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" xmlns:a=\"urn:annotation\"><semantics><mtext> \t \u{2028}</mtext><!--note--><?app p?><a:value a:k=\"a\"> z </a:value></semantics></math>"
        )
    );
}

#[test]
fn preserves_math_children_from_a_mathtools_fragment() {
    use idmlflow_core::*;
    let mut input = equation_input(V3);
    input.content=EquationContent::MathTools("pre<math xmlns='http://www.w3.org/1998/Math/MathML'><mi>a</mi></math>between<math xmlns='http://www.w3.org/1998/Math/MathML'><mn>2</mn></math>".into());
    let out = math::convert_equation(input, &[], Default::default())
        .unwrap()
        .value;
    assert_eq!(
        expanded_tree(&out.mathml),
        expanded_tree(
            "<math xmlns='http://www.w3.org/1998/Math/MathML'><mi>a</mi><mn>2</mn></math>"
        )
    );
}

#[test]
fn omits_stale_mathtools_zones_and_keeps_an_empty_math_field() {
    let ordinary = hub(MODULE, opts(), &[]).value;
    let zones = hub(&variant("zones"), opts(), &[]).value;
    assert_eq!(zones.equations.len(), 3);
    // The stale span and its run are omitted. The empty field's span and run survive.
    assert_eq!(
        zones.math_omissions.len(),
        ordinary.math_omissions.len() + 2
    );
}

fn review_wmf(bytes: &[u8]) -> idmlflow_core::OperationOutput<idmlflow_core::MathMlResult> {
    use idmlflow_core::*;
    math::convert_equation(
        equation_input(bytes),
        &[],
        MathOptions {
            debug: true,
            snapshots: MathStage::ALL.to_vec(),
            ..Default::default()
        },
    )
    .unwrap()
}
#[test]
fn review_prescripts_use_the_following_base_in_sibling_context() {
    let r = review_wmf(include_bytes!(
        "../../../../tests/fixtures/synthetic/math/prescripts.wmf"
    ));
    assert_eq!(
        expanded_tree(&r.value.snapshots[8].xml),
        expanded_tree(include_str!(
            "../../../../tests/fixtures/synthetic/math/prescripts-repair.xml"
        ))
    );
}
#[test]
fn review_xpath_operators_include_escaped_apostrophe_and_exclude_comma() {
    let r = review_wmf(include_bytes!(
        "../../../../tests/fixtures/synthetic/math/operators.wmf"
    ));
    assert_eq!(
        r.value.mathml,
        include_str!("../../../../tests/fixtures/synthetic/math/operators.mathml")
    );
}
#[test]
fn review_special_bullet_keeps_its_embellishment() {
    let r = review_wmf(include_bytes!(
        "../../../../tests/fixtures/synthetic/math/embellished.wmf"
    ));
    assert_eq!(
        r.value.mathml,
        include_str!("../../../../tests/fixtures/synthetic/math/embellished.mathml")
    );
}
#[test]
fn review_debug_diagnostics_retain_matrix_counts_and_repeats() {
    let r = review_wmf(include_bytes!(
        "../../../../tests/fixtures/synthetic/math/diagnostics.wmf"
    ));
    let values: Vec<_> = r.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(
        values,
        [
            "Unmatched Element: encoding_def",
            "Number of slots/piles doesnt match table definition! 1 slot|pile. 2 rows. 2 cols.",
            "Unmatched Element: h_just",
            "Unmatched Element: encoding_def",
            "Unmatched Element: encoding_def"
        ]
    );
    assert!(
        r.diagnostics
            .iter()
            .all(|d| d.part.as_deref() == Some("Stories/Story.xml")
                && d.locator == Some(r.value.source.locator))
    );
    assert_eq!(r.diagnostics[1].code, "matrix_dimension_mismatch");
    use idmlflow_core::*;
    let mut input = equation_input(include_bytes!(
        "../../../../tests/fixtures/synthetic/math/diagnostics.wmf"
    ));
    input.limits.max_artifact_bytes = 8192.try_into().unwrap();
    let quiet = math::convert_equation(input.clone(), &[], Default::default()).unwrap();
    assert_eq!(quiet.diagnostics.len(), 1);
    assert_eq!(quiet.diagnostics[0].message, values[1]);
    let debug = MathOptions {
        debug: true,
        ..Default::default()
    };
    assert!(math::convert_equation(input.clone(), &[], debug.clone()).is_ok());
    input.source.part = "x".repeat(1700);
    assert_eq!(
        math::convert_equation(input, &[], debug)
            .unwrap_err()
            .code(),
        "limit_exceeded"
    );
}
fn annotation_at(ns: &str, gap: &str) -> String {
    format!(
        r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><semantics><annotation-xml><s xmlns="urn:foreign" xmlns:q="{ns}" key="q:Name"><v/>{gap}<v/></s></annotation-xml></semantics></math>"#
    )
}
#[test]
fn review_compares_mixed_spaces() {
    assert_ne!(
        expanded_tree(&annotation_at("urn:first", " ")),
        expanded_tree(&annotation_at("urn:first", ""))
    );
}
#[test]
fn review_compares_qname_bindings() {
    assert_ne!(
        expanded_tree(&annotation_at("urn:first", " ")),
        expanded_tree(&annotation_at("urn:second", " "))
    );
}
#[test]
fn review_keeps_each_math_field_in_relative_text_order() {
    let result = hub_trace(
        include_bytes!("../../../../tests/fixtures/synthetic/math/mixed.idml"),
        opts(),
        &[],
    );
    assert_eq!(
        mixed_sequence(result),
        [
            "before", "x", "between", "y", "after", "attr", "left", "direct", "right", "prop"
        ]
    );
}
fn mixed_sequence(
    (result, tags): (
        idmlflow_core::OperationOutput<idmlflow_core::HubDraft>,
        Vec<RunBoundary>,
    ),
) -> Vec<String> {
    use idmlflow_core::MathSourceKind::*;
    let equations = result.value.equations;
    let mut placed = std::collections::BTreeMap::<usize, Vec<String>>::new();
    let mut fields = std::collections::BTreeSet::new();
    assert_eq!(equations.len(), 5);
    for (eq, (kind, owner, before)) in equations.iter().zip([
        (MathToolsElement, "s", Some("between")),
        (MathToolsElement, "s", Some("after")),
        (MathToolsAttribute, "mixed", Some("left")),
        (MathToolsElement, "mixed", Some("right")),
        (MathToolsProperty, "mixed", None),
    ]) {
        let field = eq.field.as_ref().unwrap();
        assert_eq!(eq.source_kind, kind);
        assert_eq!(eq.result.source.native_id.as_deref(), Some(owner));
        assert_eq!(field.source.part, eq.result.source.part);
        assert_eq!(
            field.source_node == eq.source_node,
            kind == MathToolsAttribute
        );
        assert_eq!(field.source == eq.result.source, kind == MathToolsAttribute);
        assert!(fields.insert((field.source_node, field.source.locator)));
        assert_eq!(field.attachment.parent, eq.tagged_node);
        let at = if let Some(b) = field.attachment.before {
            let b = b.get() as usize;
            assert_eq!(tags[b].parent, Some(eq.tagged_node));
            assert_eq!(tags[b].text.as_deref(), before);
            b
        } else {
            assert_eq!(before, None);
            let parent = field.attachment.parent;
            (parent.get() as usize + 1..tags.len())
                .find(|&i| tags[i].parent.is_none_or(|p| p < parent))
                .unwrap_or(tags.len())
        };
        let glyph = ParserConfig::new()
            .create_reader(eq.result.mathml.as_bytes())
            .into_iter()
            .find_map(|e| match e.unwrap() {
                XmlEvent::Characters(s) => Some(s),
                _ => None,
            })
            .unwrap();
        placed.entry(at).or_default().push(glyph);
    }
    let mut output = vec![];
    for i in 0..=tags.len() {
        if let Some(mut items) = placed.remove(&i) {
            output.append(&mut items);
        }
        if let Some(text) = tags.get(i).and_then(|t| t.text.as_ref()) {
            output.push(text.clone())
        }
    }
    output
}

#[test]
fn review_three_places_the_only_equation_under_its_paragraph() {
    let draft = hub_trace(
        include_bytes!("../../../../tests/fixtures/synthetic/math/equation-only.idml"),
        opts(),
        &[],
    );
    assert_equation_only(draft);
}

fn assert_equation_only(
    (h, tags): (
        idmlflow_core::OperationOutput<idmlflow_core::HubDraft>,
        Vec<RunBoundary>,
    ),
) {
    use idmlflow_core::*;
    assert_eq!(h.value.equations.len(), 1);
    let eq = &h.value.equations[0];
    assert_eq!(eq.source_kind, MathSourceKind::MathToolsAttribute);
    assert_eq!(eq.result.source.native_id.as_deref(), Some("mt"));
    let field = eq.field.as_ref().unwrap();
    assert_eq!(field.source_node, eq.source_node);
    assert_eq!(field.source, eq.result.source);
    assert_eq!(field.attachment.parent, eq.tagged_node);
    assert!(field.attachment.before.is_none());
    let span = &tags[eq.tagged_node.get() as usize];
    let para = &tags[span.parent.unwrap().get() as usize];
    assert_eq!(para.parent.unwrap().get(), 0);
    assert_eq!(para.element.as_deref(), Some("genPara"));
    assert_eq!(span.element.as_deref(), Some("genSpan"));
    assert_eq!(span.source_node, Some(field.source_node));
    assert!(tags.iter().all(|t| t.text.is_none()));
    assert_eq!(
        expanded_tree(&eq.result.mathml),
        expanded_tree(r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>"#)
    );
}
#[test]
fn review_three_compares_inherited_preserved_space_and_nested_resets() {
    fn row(outer: &str, inner: &str, space: &str) -> Vec<String> {
        expanded_tree(&format!(
            r#"<math xmlns="http://www.w3.org/1998/Math/MathML" {outer}><mrow {inner}><mi>x</mi>{space}<mi>y</mi></mrow></math>"#
        ))
    }
    let preserve = r#"xml:space="preserve""#;
    let reset = r#"xml:space="default""#;
    assert_ne!(row("", preserve, " "), row("", preserve, ""));
    assert_ne!(row(preserve, "", " "), row(preserve, "", ""));
    assert_eq!(row(preserve, reset, "\n  "), row(preserve, reset, ""));
    assert_eq!(row("", "", "\n  "), row("", "", ""));
}

fn assert_break_fields(
    bytes: &[u8],
    options: idmlflow_core::CompatibilityOptions,
    paragraph_text: &[&str],
    // Physical field kind, MathML identifier, paragraph and following text run.
    expected: &[(idmlflow_core::MathSourceKind, &str, usize, Option<&str>)],
) {
    use idmlflow_core::MathSourceKind::MathToolsAttribute;
    let (hub, tags) = hub_trace(bytes, options, &[]);
    let elements = |local: &str| {
        tags.iter()
            .enumerate()
            .filter(|(_, node)| node.element.as_deref() == Some(local))
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    };
    let paras = elements("genPara");
    let spans = elements("genSpan");
    assert_eq!(paras.len(), paragraph_text.len());
    assert_eq!(spans.len(), paras.len());
    for ((&para, &span), &text) in paras.iter().zip(&spans).zip(paragraph_text) {
        assert_eq!(tags[span].parent.unwrap().get() as usize, para);
        assert_eq!(tags[span].source_node, tags[spans[0]].source_node);
        let runs: Vec<_> = tags
            .iter()
            .filter(|n| n.parent.is_some_and(|p| p.get() as usize == span))
            .filter_map(|n| n.text.as_deref())
            .collect();
        if text.is_empty() {
            assert!(runs.is_empty())
        } else {
            assert_eq!(runs, [text]);
        }
    }
    assert_eq!(hub.value.equations.len(), expected.len());
    let mut fields = std::collections::BTreeSet::new();
    for (eq, &(kind, glyph, p, before)) in hub.value.equations.iter().zip(expected) {
        let field = eq.field.as_ref().unwrap();
        assert_eq!(eq.source_kind, kind);
        assert_eq!(eq.result.source.native_id.as_deref(), Some("mt"));
        assert_eq!(Some(eq.source_node), tags[spans[p]].source_node);
        assert_eq!(eq.tagged_node.get() as usize, spans[p]);
        assert_eq!(field.attachment.parent, eq.tagged_node);
        assert_eq!(
            field.source_node == eq.source_node,
            kind == MathToolsAttribute
        );
        assert_eq!(field.source == eq.result.source, kind == MathToolsAttribute);
        assert!(fields.insert((field.source_node, field.source.locator)));
        assert_eq!(
            field.attachment.before.map(|i| {
                let sibling = &tags[i.get() as usize];
                assert_eq!(sibling.parent, Some(eq.tagged_node));
                sibling.text.as_deref().unwrap()
            }),
            before
        );
        assert_eq!(
            expanded_tree(&eq.result.mathml),
            expanded_tree(&format!(
                r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>{glyph}</mi></math>"#
            ))
        );
    }
}

#[test]
fn direct_math_field_after_break_opens_a_second_styled_paragraph() {
    assert_direct_after_break(
        include_bytes!("../../../../tests/fixtures/synthetic/math/after-break.idml"),
        opts(),
    );
}

fn assert_direct_after_break(bytes: &[u8], opts: idmlflow_core::CompatibilityOptions) {
    assert_break_fields(
        bytes,
        opts,
        &["before", ""],
        &[(
            idmlflow_core::MathSourceKind::MathToolsElement,
            "x",
            1,
            None,
        )],
    );
}

#[test]
fn relocated_math_fields_across_breaks_use_document_order() {
    assert_fields_across_breaks(
        include_bytes!("../../../../tests/fixtures/synthetic/math/field-breaks.idml"),
        opts(),
    );
}

fn assert_fields_across_breaks(bytes: &[u8], opts: idmlflow_core::CompatibilityOptions) {
    use idmlflow_core::MathSourceKind::*;
    assert_break_fields(
        bytes,
        opts,
        &["first", "second", ""],
        &[
            (MathToolsAttribute, "attr", 0, Some("first")),
            (MathToolsElement, "direct", 1, Some("second")),
            (MathToolsProperty, "prop", 2, None),
        ],
    );
}

#[test]
fn repeated_math_field_retains_its_physical_source_and_both_paragraph_placements() {
    let (hub, tags) = hub_trace(
        include_bytes!("../../../../tests/fixtures/synthetic/math/repeated-after-break.idml"),
        opts(),
        &[],
    );
    let paras: Vec<_> = tags
        .iter()
        .enumerate()
        .filter(|(_, t)| t.element.as_deref() == Some("genPara"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(paras.len(), 4);
    let equations = &hub.value.equations;
    assert_eq!(equations.len(), 2);
    let first = equations[0].field.as_ref().unwrap();
    let second = equations[1].field.as_ref().unwrap();
    assert_eq!(first.source_node, second.source_node);
    assert_eq!(first.source, second.source);
    assert_ne!(first.attachment.parent, second.attachment.parent);
    for (field, para) in [(first, paras[1]), (second, paras[3])] {
        let span = &tags[field.attachment.parent.get() as usize];
        assert_eq!(span.element.as_deref(), Some("genSpan"));
        assert_eq!(span.parent.unwrap().get() as usize, para);
        assert!(field.attachment.before.is_none());
    }
}
