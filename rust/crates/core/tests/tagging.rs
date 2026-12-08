mod support;
use idmlflow_core::*;
use serde_json::{Value, json};

fn source(case: &str) -> (Engine, DocumentId, CompoundId, SortedId) {
    let mut e = Engine::new();
    let mut limits = support::test_limits();
    limits.max_part_bytes = 8192.try_into().unwrap();
    limits.max_xml_nodes = 2000.try_into().unwrap();
    limits.max_artifact_bytes = 2000000.try_into().unwrap();
    let doc = e
        .open(&support::fixture(case), support::manifest(case), limits)
        .unwrap()
        .value;
    let mut options = CompatibilityOptions::default();
    options
        .overrides
        .insert("output-items-not-on-workspace".into(), true.into());
    options.overrides.insert("srcpaths".into(), true.into());
    let c = e.build_compound(doc, options.clone()).unwrap().value;
    let s = e.build_sorted(c, options).unwrap().value;
    (e, doc, c, s)
}

#[test]
fn normalizes_boundaries_before_resolving_named_nested_styles() {
    let (e, doc, compound, s) = source("named-nested");
    let view = e.compound_document(compound).unwrap().value;
    let resolved = e.resolved_source(s).unwrap().value;
    let node = |i: SafeInteger| {
        let source = &view.nodes[i.get() as usize];
        &e.xml_part(doc, &view.parts[source.part.get() as usize])
            .unwrap()
            .value
            .nodes[source.source_node.get() as usize]
    };
    assert_ne!(
        resolved.paragraphs[0].runs[0].source_node,
        resolved.paragraphs[1].runs[0].source_node
    );
    for p in &resolved.paragraphs {
        for r in &p.runs {
            assert_eq!(
                resolved.ordered_nodes[r.placement.get() as usize].node,
                r.source_node
            );
            let XmlNodeKind::Text { value } = &node(r.source_node).kind else {
                panic!("expected native text")
            };
            let range = r.range.unwrap();
            assert_eq!(range.unit, OffsetUnit::UnicodeScalar);
            assert_eq!(
                r.text,
                value
                    .chars()
                    .skip(range.start.get() as usize)
                    .take((range.end.get() - range.start.get()) as usize)
                    .collect::<String>()
            );
            if let Some(n) = &r.nested {
                assert_eq!(
                    node(n.instruction_node).element_name().unwrap().local,
                    "ListItem"
                );
            }
        }
    }
    let model = serde_json::to_value(e.resolved_source(s).unwrap().value).unwrap();
    assert_eq!(model["storyOrder"], json!(["main"]));
    let mut actual = vec![];
    for para in model["paragraphs"].as_array().into_iter().flatten() {
        assert_eq!(para["style"]["nativeId"], "ParagraphStyle/Child");
        for run in para["runs"].as_array().unwrap() {
            assert_eq!(run["characterStyle"]["nativeId"], "CharacterStyle/Original");
            actual.push(json!([
                run["text"],
                run["nested"]["style"]["nativeId"],
                run["range"]["start"],
                run["range"]["end"],
                run["nested"]["dropCapLines"]
            ]));
        }
    }
    let expected: Value = json!([
        ["😀", "CharacterStyle/Initial", 0, 1, 3],
        ["A\u{202f}B", "CharacterStyle/Lead", 1, 4, null],
        ["\u{2009}C", null, 4, 6, null],
        ["É", "CharacterStyle/Initial", 0, 1, 3],
        ["D", "CharacterStyle/Lead", 1, 2, null],
        ["\u{2009}E", null, 2, 4, null]
    ]);
    assert_eq!(actual, expected.as_array().unwrap().as_slice());
}

#[test]
fn extracts_embedded_tags_corrects_native_style_and_retains_controls() {
    let (mut e, doc, _, s) = source("embedded-tags");
    let t = e
        .to_tagged(
            s,
            CompatibilityOptions {
                entrypoint: "P004".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let tagged = e.tagged_document(t).unwrap().value;
    let names: Vec<_> = tagged
        .nodes
        .iter()
        .filter_map(|n| n.name.as_ref().map(|v| v.local.as_str()))
        .collect();
    assert!(names.contains(&"keep") && !names.contains(&"remove"));
    assert!(names.contains(&"plate") && names.contains(&"genTable") && names.contains(&"genCell"));
    let by_name = |local: &str| {
        tagged
            .nodes
            .iter()
            .find(|n| n.name.as_ref().is_some_and(|q| q.local == local))
            .unwrap()
    };
    assert_eq!(
        by_name("genTable").attributes["{http://transpect.io/idml2xml}width"],
        "42"
    );
    assert_eq!(
        by_name("genCell").attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}ccolwidth"],
        "42"
    );
    assert_eq!(
        by_name("td").attributes["{http://ns.adobe.com/AdobeInDesign/5.0/}cellstyle"],
        "New"
    );
    assert!(
        !by_name("td")
            .attributes
            .contains_key("{http://transpect.io/idml2xml}cellstyle-was")
    );
    assert_eq!(
        by_name("em").attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}cstyle"],
        "Original"
    );
    assert!(names.contains(&"genDoc"));
    assert_eq!(
        by_name("aside").attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle"],
        "Body"
    );
    let headings: Vec<_> = tagged
        .nodes
        .iter()
        .filter(|n| n.name.as_ref().is_some_and(|q| q.local == "head"))
        .collect();
    assert_eq!(headings.len(), 1);
    let h = headings[0];
    assert_eq!(
        h.name.as_ref().unwrap().namespace.as_deref(),
        Some("urn:editorial")
    );
    assert_eq!(
        h.attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle"],
        "Old"
    );
    assert_eq!(h.attributes["lang"], "de");
    let hi = tagged
        .nodes
        .iter()
        .position(|n| std::ptr::eq(h, n))
        .unwrap() as u64;
    let children: Vec<_> = tagged
        .nodes
        .iter()
        .filter(|n| {
            n.parent.is_some_and(|p| p.get() == hi)
                && n.name.as_ref().is_some_and(|q| q.local == "genPara")
        })
        .collect();
    assert_eq!(children.len(), 2);
    for (i, p) in children.iter().enumerate() {
        assert_eq!(
            p.attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle"],
            "Body"
        );
        assert!(
            p.source_path
                .as_ref()
                .unwrap()
                .ends_with(&format!(";n={}", i + 1))
        );
    }
    let roles: Vec<_> = tagged
        .nodes
        .iter()
        .filter_map(|n| n.attributes.get("role").map(String::as_str))
        .collect();
    assert_eq!(roles, ["indent-to-here", "right", "hub:page-number"]);
    let paras = &e.resolved_source(s).unwrap().value.paragraphs;
    assert!(
        paras
            .iter()
            .flat_map(|p| &p.runs)
            .any(|r| r.kind == RunKind::VariableResult && r.text == "stored\u{feff}")
    );
    e.release_stage(StageRef::Sorted(s)).unwrap();
    assert_eq!(e.tagged_document(t).unwrap_err().code(), "invalid_handle");
    assert_eq!(
        e.source_bytes(doc).unwrap().value,
        support::fixture("embedded-tags")
    );
}

#[test]
fn joins_adjacent_equal_spans_but_keeps_ranges_and_ace_source() {
    let (mut e, _, _, s) = source("tagging-boundaries");
    let p = &e.resolved_source(s).unwrap().value.paragraphs;
    assert_eq!(p.len(), 2);
    assert_eq!(
        p[0].runs[0].character_style.as_ref().unwrap().native_id,
        "CharacterStyle/Original"
    );
    assert_ne!(p[0].runs[0].paragraph_range, p[0].runs[1].paragraph_range);
    assert_eq!(
        p[0].runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>(),
        ["x", "y"]
    );
    let spans: Vec<_> = p[1]
        .runs
        .iter()
        .map(|r| {
            (
                r.kind,
                r.text.as_str(),
                r.nested.as_ref().map(|n| n.style.native_id.as_str()),
            )
        })
        .collect();
    assert_eq!(
        spans,
        [
            (RunKind::Text, "1́𐐀", Some("CharacterStyle/Lead")),
            (RunKind::Text, "β", Some("CharacterStyle/Lead")),
            (RunKind::Text, ";", Some("CharacterStyle/Initial")),
            (RunKind::EndNestedStyle, "", Some("CharacterStyle/Initial")),
            (RunKind::Text, "!", None)
        ]
    );
    let t = e
        .to_tagged(
            s,
            CompatibilityOptions {
                entrypoint: "P004".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    let span = nodes
        .iter()
        .filter(|n| {
            n.attributes
                .get("{http://ns.adobe.com/AdobeInDesign/4.0/}cstyle")
                .is_some_and(|s| s == "Original")
        })
        .collect::<Vec<_>>();
    assert_eq!(span.len(), 1);
    assert_eq!(
        span[0]
            .source_path
            .as_ref()
            .unwrap()
            .split_whitespace()
            .count(),
        2
    );
}

#[test]
fn failed_tag_amplification_leaves_the_source_and_sorted_stage_live() {
    let name = "amplified-tags";
    let input = support::fixture(name);
    let mut l = support::test_limits();
    l.max_xml_nodes = 2000.try_into().unwrap();
    l.max_xml_text_bytes = 8000.try_into().unwrap();
    l.max_artifact_bytes = 110000.try_into().unwrap();
    let mut e = Engine::new();
    let doc = e.open(&input, vec![], l).unwrap().value;
    let mut o = CompatibilityOptions::default();
    o.overrides
        .insert("output-items-not-on-workspace".into(), true.into());
    let c = e.build_compound(doc, o.clone()).unwrap().value;
    let s = e.build_sorted(c, o.clone()).unwrap().value;
    assert_eq!(e.to_tagged(s, o).unwrap_err().code(), "limit_exceeded");
    assert_eq!(e.resolved_source(s).unwrap().value.paragraphs.len(), 51);
    assert_eq!(e.source_bytes(doc).unwrap().value, input);
}

#[test]
fn applies_tagging_profile_without_mutating_the_sorted_source() {
    let (mut e, _, _, s) = source("embedded-tags");
    let discard = CompatibilityOptions {
        entrypoint: "P001".into(),
        ..Default::default()
    };
    let t = e.to_tagged(s, discard).unwrap().value;
    let model = e.tagged_document(t).unwrap().value;
    assert!(model.discard_tagging);
    assert!(model.nodes.iter().all(|n| n.origin != TagOrigin::Embedded));
    assert!(model.nodes.iter().filter_map(|n| n.run).any(|id| {
        e.resolved_source(s).unwrap().value.paragraphs[id.paragraph.get() as usize].runs
            [id.run.get() as usize]
            .text
            == "stored\u{feff}"
    }));
    assert!(!e.resolved_source(s).unwrap().value.xml_tags.is_empty());
}

#[test]
fn pulls_the_labelled_destination_break_into_the_referenced_story_once() {
    let (mut e, _, _, s) = source("destination-boundaries");
    let t = e
        .to_tagged(
            s,
            CompatibilityOptions {
                entrypoint: "P004".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    let root = nodes
        .iter()
        .position(|n| n.name.as_ref().is_some_and(|q| q.local == "book"))
        .unwrap();
    let children: Vec<_> = nodes
        .iter()
        .filter(|n| n.parent.is_some_and(|p| p.get() as usize == root))
        .filter_map(|n| n.name.as_ref().map(|q| q.local.as_str()))
        .collect();
    assert_eq!(children, ["genPara", "parsep", "genPara"]);
    let p = &e.resolved_source(s).unwrap().value.paragraphs;
    assert_eq!(p.len(), 2);
    let body: Vec<_> = nodes
        .iter()
        .filter_map(|n| n.run)
        .map(|id| {
            p[id.paragraph.get() as usize].runs[id.run.get() as usize]
                .text
                .as_str()
        })
        .collect();
    assert_eq!(body, ["before", "after"]);
}

#[test]
fn retains_consolidated_range_occurrences_and_paths() {
    let (mut e, _, compound, s) = source("review");
    let resolved = e.resolved_source(s).unwrap().value;
    for (a, z, count) in [("equal A", "equal B", 1), ("mixed A", "mixed B", 2)] {
        let p = resolved
            .paragraphs
            .iter()
            .find(|p| p.runs.iter().any(|r| r.text == a))
            .unwrap();
        assert!(p.runs.iter().any(|r| r.text == z), "common group {a}");
        let j = serde_json::to_value(p).unwrap();
        assert_eq!(j["constituents"].as_array().map(Vec::len), Some(2));
        assert_eq!(j["distinctStyles"], count);
        for (member, run) in j["constituents"].as_array().unwrap().iter().zip(&p.runs) {
            assert_eq!(member["sourceNode"], run.paragraph_range.get());
            let at = member["placement"].as_u64().unwrap() as usize;
            assert_eq!(resolved.ordered_nodes[at].node, run.paragraph_range);
        }
    }
    let mut o = CompatibilityOptions::default();
    o.overrides.insert("srcpaths".into(), true.into());
    let t = e.to_tagged(s, o).unwrap().value;
    let doc = e.tagged_document(t).unwrap().value;
    let c = e.compound_document(compound).unwrap().value;
    let p = e
        .resolved_source(s)
        .unwrap()
        .value
        .paragraphs
        .iter()
        .find(|p| p.runs.iter().any(|r| r.text == "equal A"))
        .unwrap();
    let expected = p
        .runs
        .iter()
        .map(|r| {
            c.nodes[r.paragraph_range.get() as usize]
                .source_path
                .as_deref()
                .unwrap()
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        doc.nodes
            .iter()
            .any(|n| n.source_path.as_deref() == Some(expected.as_str()))
    );
}

#[test]
fn preserves_property_hierarchy_milestones_and_groups_pseudoparagraphs() {
    let (mut e, doc, compound, s) = source("review");
    let source = e.resolved_source(s).unwrap().value;
    assert!(
        source
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::XmlContent
                && r.value.as_deref() == Some("missing")
                && r.target.is_none())
    );
    let t = e
        .to_tagged(s, CompatibilityOptions::default())
        .unwrap()
        .value;
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    let named = |i: usize| nodes[i].name.as_ref().map(|q| q.local.as_str());
    assert!(nodes.iter().enumerate().any(|(i, n)| {
        named(i) == Some("Leading")
            && n.parent
                .is_some_and(|p| named(p.get() as usize) == Some("Properties"))
    }));
    assert!(
        nodes
            .iter()
            .any(|n| n.name.as_ref().is_some_and(|q| q.local == "milestone"))
    );
    assert!(
        !nodes
            .iter()
            .any(|n| n.name.as_ref().is_some_and(|q| q.local == "unmatched"))
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|n| n.name.as_ref().is_some_and(|q| q.local == "section"))
            .count(),
        1
    );
    let frames: Vec<_> = nodes
        .iter()
        .filter(|n| {
            n.attributes
                .get("{http://transpect.io/idml2xml}elementName")
                .is_some_and(|v| v == "Group")
        })
        .collect();
    assert_eq!(frames.len(), 1);
    let c = e.compound_document(compound).unwrap().value;
    let native = &c.nodes[frames[0].source_node.unwrap().get() as usize];
    let part = e
        .xml_part(doc, &c.parts[native.part.get() as usize])
        .unwrap()
        .value;
    assert_eq!(
        part.nodes[native.source_node.get() as usize].attribute(None, "Self"),
        Some("inner")
    );
}

#[test]
fn nested_instructions_follow_their_own_mixed_range_style() {
    let (e, _, _, s) = source("mixed-nested");
    let src = e.resolved_source(s).unwrap().value;
    let p = src
        .paragraphs
        .iter()
        .find(|p| p.distinct_styles.get() == 2)
        .unwrap();
    assert!(p.style.is_none());
    let keys: Vec<_> = p
        .constituents
        .iter()
        .map(|c| c.style.as_ref().unwrap().native_id.as_str())
        .collect();
    assert_eq!(keys, ["ParagraphStyle/Body", "ParagraphStyle/Child"]);
    let first = &p.constituents[0];
    let second = &p.constituents[1];
    assert!(p.runs.iter().any(|r| r.text == "mixed A"
        && r.paragraph_placement == first.placement
        && r.nested.is_none()));
    assert!(p.runs.iter().any(|r| {
        r.text == "m"
            && r.paragraph_placement == second.placement
            && r.nested
                .as_ref()
                .is_some_and(|s| s.style.native_id == "CharacterStyle/Initial")
    }));
}

#[test]
fn cstyled_embedded_element_selects_its_csr_across_outer_xml() {
    let (mut e, _, _, s) = source("ancestry");
    let t = e
        .to_tagged(s, CompatibilityOptions::default())
        .unwrap()
        .value;
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    let (i, inner) = nodes
        .iter()
        .enumerate()
        .find(|(_, n)| n.name.as_ref().is_some_and(|q| q.local == "probe"))
        .unwrap();
    assert_eq!(
        inner.attributes.get("Tracking").map(String::as_str),
        Some("17")
    );
    let props = nodes
        .iter()
        .position(|n| {
            n.parent.is_some_and(|p| p.get() == i as u64)
                && n.name.as_ref().is_some_and(|q| q.local == "Properties")
        })
        .unwrap();
    assert!(
        nodes
            .iter()
            .any(|n| n.parent.is_some_and(|p| p.get() == props as u64)
                && n.name.as_ref().is_some_and(|q| q.local == "AppliedFont"))
    );
}

#[test]
fn uses_first_present_style_after_styleless_prefix() {
    let (mut e, _, compound, s) = source("selections");
    let src = e.resolved_source(s).unwrap().value;
    let (pi, p) = src
        .paragraphs
        .iter()
        .enumerate()
        .find(|(_, p)| p.constituents.len() == 2 && p.constituents[0].style.is_none())
        .unwrap();
    assert_eq!(
        p.style.as_ref().map(|k| k.native_id.as_str()),
        Some("ParagraphStyle/Child")
    );
    assert_eq!(p.runs[0].text, "p");
    assert_eq!(p.runs[0].paragraph_placement, p.constituents[0].placement);
    assert_eq!(
        p.runs[0].nested.as_ref().unwrap().style.native_id,
        "CharacterStyle/Initial"
    );
    let c = e.compound_document(compound).unwrap().value;
    let paths = p
        .constituents
        .iter()
        .map(|m| {
            c.nodes[m.source_node.get() as usize]
                .source_path
                .as_deref()
                .unwrap()
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut o = CompatibilityOptions::default();
    o.overrides.insert("srcpaths".into(), true.into());
    let t = e.to_tagged(s, o).unwrap().value;
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    assert!(nodes.iter().any(|n| {
        n.name.as_ref().is_some_and(|q| q.local == "genPara")
            && n.attributes
                .get("{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle")
                .is_some_and(|s| s == "Child")
            && n.source_path.as_deref() == Some(&paths)
    }));
    assert!(nodes.iter().any(|n| {
        n.run
            .is_some_and(|r| r.paragraph.get() == pi as u64 && r.run.get() == 0)
    }));
}

#[test]
fn tags_an_empty_placement_arena_without_a_source_root() {
    let (mut e, doc, c, s) = source("empty-tagged");
    assert!(e.resolved_source(s).unwrap().value.ordered_nodes.is_empty());
    let t = e
        .to_tagged(s, CompatibilityOptions::default())
        .unwrap()
        .value;
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name.as_ref().unwrap().local, "doc");
    assert!(nodes[0].placement.is_none() && nodes[0].source_node.is_none());
    assert!(
        e.resolved_source(s).is_ok()
            && e.compound_document(c).is_ok()
            && e.xml_part(doc, "designmap.xml").is_ok()
    );
}

#[test]
fn gp2_distinguishes_ordinary_pis_ace_and_style_prefixes() {
    let (mut e, _, _, s) = source("selections");
    let t = e
        .to_tagged(s, CompatibilityOptions::default())
        .unwrap()
        .value;
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    for (name, grouped) in [
        ("ordinary-section", false),
        ("ace-section", true),
        ("invalid-section", false),
        ("empty-result", true),
        ("only-feff", false),
    ] {
        let selected: Vec<_> = nodes
            .iter()
            .filter(|n| n.name.as_ref().is_some_and(|q| q.local == name))
            .collect();
        assert!(!selected.is_empty());
        assert_eq!(
            selected.iter().any(|n| n
                .attributes
                .get("{http://transpect.io/idml2xml}reason")
                .is_some_and(|s| s.split_ascii_whitespace().any(|w| w == "ac6"))),
            grouped,
            "{name}"
        );
        if !grouped {
            assert_eq!(selected.len(), 3);
        }
    }
    let src = e.resolved_source(s).unwrap().value;
    assert!(nodes.iter().filter_map(|n| n.run).any(|r| {
        src.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize].kind
            == RunKind::ProcessingInstruction
    }));
}

#[test]
fn review_three_retains_equation_only_style_ranges_without_text_runs() {
    let data = include_bytes!("../../../../tests/fixtures/synthetic/math/equation-only.idml");
    let mut e = Engine::new();
    let options = CompatibilityOptions {
        entrypoint: "P001".into(),
        overrides: [("output-items-not-on-workspace".into(), true.into())].into(),
    };
    let mut limits = support::test_limits();
    limits.max_artifact_bytes = 2000000.try_into().unwrap();
    let d = e.open(data, vec![], limits).unwrap().value;
    let c = e.build_compound(d, options.clone()).unwrap().value;
    let s = e.build_sorted(c, options.clone()).unwrap().value;
    let resolved = e.resolved_source(s).unwrap().value;
    assert_eq!(resolved.paragraphs.len(), 1);
    let p = &resolved.paragraphs[0];
    assert!(p.runs.is_empty());
    assert_eq!(
        p.style.as_ref().unwrap().native_id,
        "ParagraphStyle/$ID/NormalParagraphStyle"
    );
    let t = e.to_tagged(s, options).unwrap().value;
    let tags = &e.tagged_document(t).unwrap().value.nodes;
    let para = tags
        .iter()
        .position(|n| n.name.as_ref().is_some_and(|q| q.local == "genPara"))
        .unwrap();
    let span = tags
        .iter()
        .find(|n| n.name.as_ref().is_some_and(|q| q.local == "genSpan"))
        .unwrap();
    assert_eq!(span.parent.unwrap().get() as usize, para);
    assert_eq!(span.attributes.get("Self").map(String::as_str), Some("mt"));
    let aid = "{http://ns.adobe.com/AdobeInDesign/4.0/}";
    assert_eq!(
        span.attributes[&format!("{aid}cstyle")],
        "No character style"
    );
    assert_eq!(
        tags[para].attributes[&format!("{aid}pstyle")],
        "NormalParagraphStyle"
    );
    assert!(tags.iter().all(|n| n.run.is_none()));
}

#[test]
fn math_field_after_break_retains_the_shared_source_range_in_each_paragraph() {
    let data = include_bytes!("../../../../tests/fixtures/synthetic/math/after-break.idml");
    let mut e = Engine::new();
    let options = CompatibilityOptions {
        entrypoint: "P001".into(),
        overrides: [("output-items-not-on-workspace".into(), true.into())].into(),
    };
    let mut limits = support::test_limits();
    limits.max_artifact_bytes = 2000000.try_into().unwrap();
    let d = e.open(data, vec![], limits).unwrap().value;
    let c = e.build_compound(d, options.clone()).unwrap().value;
    let s = e.build_sorted(c, options.clone()).unwrap().value;
    let resolved = e.resolved_source(s).unwrap().value;
    assert_eq!(resolved.paragraphs.len(), 2);
    let first = &resolved.paragraphs[0];
    let second = &resolved.paragraphs[1];
    assert_eq!(first.runs.len(), 1);
    assert_eq!(first.runs[0].text, "before");
    assert!(first.end_break.is_some());
    assert!(second.runs.is_empty());
    assert!(second.end_break.is_none());
    assert!(first.math_tools_ranges.is_empty());
    assert_eq!(second.math_tools_ranges.len(), 1);
    assert_eq!(first.style, second.style);
    let tag = e.to_tagged(s, options).unwrap().value;
    let tags = &e.tagged_document(tag).unwrap().value.nodes;
    let spans: Vec<_> = tags
        .iter()
        .filter(|n| n.name.as_ref().is_some_and(|q| q.local == "genSpan"))
        .collect();
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].placement, spans[1].placement);
    assert_eq!(spans[0].source_node, spans[1].source_node);
    assert_ne!(spans[0].parent, spans[1].parent);
    for span in spans {
        assert_eq!(span.attributes["Self"], "mt");
        assert_eq!(
            span.attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}cstyle"],
            "No character style"
        );
        let para = &tags[span.parent.unwrap().get() as usize];
        assert_eq!(para.name.as_ref().unwrap().local, "genPara");
        assert_eq!(
            para.attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle"],
            "NormalParagraphStyle"
        );
    }
    assert_eq!(tags.iter().filter(|n| n.run.is_some()).count(), 1);
}
