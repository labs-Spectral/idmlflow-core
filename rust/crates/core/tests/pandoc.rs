#[path = "support/image_derivatives.rs"]
mod image_derivatives;
mod support;

use idmlflow_core::*;
use serde_json::json;
use support::{fixture, manifest, test_limits};

// Exercise the same private list serializer that final projection consumes.
#[path = "../src/editorial/pandoc.rs"]
mod pandoc;

fn profile() -> MappingProfile {
    serde_json::from_value(json!({"name":"List proof","rules":[
        {"source":{"category":"paragraph","name":"Items"},"target":{"kind":"NativeList"}},
        {"source":{"category":"paragraph","name":"Bullets"},"target":{"kind":"NativeList"}},
        {"source":{"category":"paragraph","name":"Body"},"target":{"kind":"Para"}},
        {"source":{"category":"paragraph","name":"Title"},"target":{"kind":"Header","level":1}},
        {"source":{"category":"character","name":"Counter"},"target":{"kind":"Strong"}}
    ]}))
    .unwrap()
}
fn mapped(case: &str, profile: MappingProfile) -> (Engine, EditorialId, MappedId) {
    named(&format!("pandoc-list-{case}"), profile)
}
fn named(name: &str, profile: MappingProfile) -> (Engine, EditorialId, MappedId) {
    selected(name, profile, EditorialProfile::default())
}
fn selected(
    name: &str,
    profile: MappingProfile,
    selection: EditorialProfile,
) -> (Engine, EditorialId, MappedId) {
    let mut l = test_limits();
    l.max_package_bytes = 50_000.try_into().unwrap();
    l.max_part_bytes = 20_000.try_into().unwrap();
    l.max_xml_text_bytes = 20_000.try_into().unwrap();
    l.max_entries = 64.try_into().unwrap();
    l.max_expanded_bytes = 100_000.try_into().unwrap();
    l.max_xml_depth = 64.try_into().unwrap();
    l.max_xml_nodes = 4_096.try_into().unwrap();
    l.max_artifact_bytes = 4_000_000.try_into().unwrap();
    let mut e = Engine::new();
    let d = e.open(&fixture(&name), manifest(&name), l).unwrap().value;
    let ed = e.build_editorial(d, selection).unwrap().value;
    let map = e.apply_mapping(ed, profile).unwrap().value;
    (e, ed, map)
}
fn text(mapped: &MappedDocument, i: SafeInteger) -> String {
    mapped.paragraphs[i.get() as usize]
        .runs
        .iter()
        .map(|r| r.text.as_str())
        .collect()
}
fn number(i: u64) -> SafeInteger {
    i.try_into().unwrap()
}

#[test]
fn builds_real_lists_without_inventing_labels_or_math() {
    let (e, _, m) = mapped("structure", profile());
    let mapped = e.mapped_document(m).unwrap().value;
    let analysis = e.analyze_lists(m, &[]).unwrap().value;
    analysis.validate().unwrap();
    assert_eq!(analysis.lists.len(), 4);
    let mut leaf = |i| Ok(vec![json!({"t":"Para","c":pandoc::prose(&text(mapped,i))})]);
    let ast = json!({"blocks":[pandoc::list(&analysis, 0, &mut leaf).unwrap()]});
    assert_eq!(ast["blocks"][0]["t"], "OrderedList");
    assert_eq!(ast["blocks"][0]["c"][0][0], 4);
    assert_eq!(
        ast["blocks"][0]["c"][0],
        json!([4,{"t":"Decimal"},{"t":"Period"}])
    );
    assert_eq!(
        ast["blocks"][0]["c"][1],
        json!([
            [{"t":"Para","c":[{"t":"Str","c":"first"}]},
             {"t":"Para","c":[{"t":"Str","c":"within"}]},
             {"t":"BulletList","c":[[{"t":"Para","c":[{"t":"Str","c":"nested"}]}]]}],
            [{"t":"Para","c":[{"t":"Str","c":"second"}]}]
        ])
    );
    assert!(!ast.to_string().contains(r#""c":"4.""#));
    let resumed = pandoc::list(&analysis, 2, &mut leaf).unwrap();
    assert_eq!(resumed["c"][0][0], 6);
    let reset = pandoc::list(&analysis, 3, &mut leaf).unwrap();
    assert_eq!(
        reset["c"][0],
        json!([4, {"t":"LowerAlpha"}, {"t":"TwoParens"}])
    );
}
#[test]
fn separates_stories_cells_and_notes_using_native_container_occurrences() {
    let (e, _, m) = mapped("containers", profile());
    let view = e.analyze_lists(m, &[]).unwrap().value;
    view.validate().unwrap();
    let containers: std::collections::BTreeSet<_> =
        view.lists.iter().map(|l| l.container).collect();
    assert_eq!(containers.len(), 5);
    assert!(
        view.lists
            .iter()
            .all(|l| l.items.len() == 1 && l.attributes.as_ref().unwrap().start.get() == 4)
    );
}
#[test]
fn materializes_qualified_heading_and_body_markers_and_counts_neutral_bullets() {
    let (e, _, m) = mapped("labels", profile());
    let view = e.analyze_lists(m, &[]).unwrap().value;
    let markers = serde_json::to_value(&view.markers).unwrap();
    assert_eq!(
        markers[0]["disposition"],
        json!({"kind":"materialized","label":"Chapter IV.\t","rule":4})
    );
    assert_eq!(
        markers[1]["disposition"],
        json!({"kind":"materialized","label":"V)\t","rule":null})
    );
    assert_eq!(markers[2]["disposition"]["kind"], "neutralizedBullet");
    assert_eq!(view.neutralized_bullets.get(), 1);
    assert_eq!(
        text(e.mapped_document(m).unwrap().value, number(2)),
        "• typed"
    );
    assert_eq!(
        view.validate().unwrap_err().code(),
        "unrepresentable-list-expression"
    );
    let mut explicit = profile();
    explicit.rules[0].generated_number_policy = GeneratedNumberPolicy::Materialize;
    let (e, _, m) = mapped("labels", explicit);
    let view = e.analyze_lists(m, &[]).unwrap().value;
    view.validate().unwrap();
    assert_eq!(
        serde_json::to_value(&view.markers[3]).unwrap()["disposition"]["label"],
        "Part 6:"
    );
    let mut no_marker_style = profile();
    no_marker_style.rules.pop();
    let (e, _, m) = mapped("labels", no_marker_style);
    let view = e.analyze_lists(m, &[]).unwrap().value;
    assert_eq!(view.validate().unwrap_err().code(), "unmapped");
}
#[test]
fn omission_has_occurrence_scope_and_never_seeds_a_dependent_counter() {
    let (e, ed, m) = mapped("uncertain", profile());
    let first = OmitGeneratedNumber {
        editorial: ed,
        paragraph: number(0),
    };
    let before = e.analyze_lists(m, &[]).unwrap().value;
    assert_eq!(
        before.validate().unwrap_err().code(),
        "unknown-numbering-continuation"
    );
    let view = e.analyze_lists(m, &[first]).unwrap().value;
    assert_eq!(view.omitted_numbers.get(), 1);
    let marks = serde_json::to_value(&view.markers).unwrap();
    assert_eq!(marks[0]["disposition"]["kind"], "omitted");
    assert_eq!(marks[0]["disposition"]["scope"], "occurrence");
    assert_eq!(marks[0]["properties"]["NumberingContinue"], "true");
    assert_eq!(marks[0]["numberingScope"]["acrossDocuments"], true);
    assert_eq!(marks[2]["counter"], 4);
    assert_eq!(marks[0]["source"]["part"], "Stories/Book.xml");
    assert_eq!(
        text(e.mapped_document(m).unwrap().value, number(0)),
        "17. typed"
    );
    assert_eq!(
        marks[1]["disposition"]["diagnostic"]["code"],
        "unknown-numbering-continuation"
    );
    assert_eq!(marks[2]["disposition"]["kind"], "native");
    assert_eq!(marks[3]["disposition"]["kind"], "native");
    assert_eq!(
        marks[4]["disposition"]["diagnostic"]["code"],
        "invalid-list-level"
    );
    assert_eq!(
        marks[5]["disposition"]["diagnostic"]["code"],
        "unsupported-numbering-format"
    );
    assert_eq!(
        marks[6]["disposition"]["diagnostic"]["code"],
        "missing-numbering-level"
    );
    let mut p = profile();
    p.rules[0].generated_number_policy = GeneratedNumberPolicy::Omit;
    p.rules[3].generated_number_policy = GeneratedNumberPolicy::Omit;
    let (e, _, m) = mapped("uncertain", p);
    let all = e.analyze_lists(m, &[]).unwrap().value;
    all.validate().unwrap();
    assert_eq!(all.omitted_numbers.get(), 7);
    assert!(all.lists.is_empty());
    assert!(
        serde_json::to_value(&all.markers)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["disposition"]["scope"] == "reusableRule")
    );
    assert!(
        serde_json::to_value(&e.mapped_document(m).unwrap().value.profile)
            .unwrap()
            .get("paragraph")
            .is_none()
    );
}

#[test]
fn scoped_restart_uses_effective_native_policy_records_and_parent_values() {
    let mut p = profile();
    let mut nested = p.rules[0].clone();
    nested.source.name = "Nested".into();
    p.rules.push(nested);
    let (e, _, id) = mapped("restarts", p);
    let analysis = e.analyze_lists(id, &[]).unwrap().value;
    let markers = serde_json::to_value(&analysis.markers).unwrap();
    assert_eq!(
        markers[3]["properties"]["NumberingRestartPolicy"],
        "AnyPreviousLevel"
    );
    assert_eq!(markers[3]["properties"]["NumberingRestartUpperLevel"], "0");
    assert_eq!(markers[3]["disposition"]["kind"], "native");
    assert_eq!(markers[4]["disposition"]["kind"], "native");
    assert_eq!(
        analysis.lists[2].attributes.as_ref().unwrap().start.get(),
        3
    );
    assert_eq!(analysis.lists[2].items.len(), 2);
    assert_eq!(
        markers[6]["properties"]["NumberingRestartPolicy"],
        "Unrecognized"
    );
    assert_eq!(
        markers[6]["disposition"]["diagnostic"]["code"],
        "unsupported-numbering-restart"
    );
    assert_eq!(markers[7]["disposition"]["label"], "6.II.");
}
#[test]
fn native_list_without_an_explicit_body_mapping_keeps_its_structure() {
    let (e, _, id) = mapped("defaults", MappingProfile::default());
    let v = e.analyze_lists(id, &[]).unwrap().value;
    v.validate().unwrap();
    assert_eq!(v.lists.len(), 1);
    assert_eq!(v.lists[0].items.len(), 2);
    assert_eq!(v.lists[0].attributes.as_ref().unwrap().start.get(), 4);
}
#[test]
fn occurrence_decisions_reject_foreign_generations_duplicates_and_non_numbered_targets() {
    let (e, ed, id) = mapped("structure", profile());
    let n = |i| OmitGeneratedNumber {
        editorial: ed,
        paragraph: number(i),
    };
    // A second editorial generation of the same source has different handle identity.
    let mut engine = e;
    let source = engine
        .open(&fixture("pandoc-list-structure"), vec![], {
            let mut l = test_limits();
            l.max_xml_depth = 64.try_into().unwrap();
            l.max_xml_nodes = 4096.try_into().unwrap();
            l.max_artifact_bytes = 4_000_000.try_into().unwrap();
            l
        })
        .unwrap()
        .value;
    let other = engine
        .build_editorial(source, EditorialProfile::default())
        .unwrap()
        .value;
    assert_ne!(other, ed);
    assert!(engine.analyze_lists(id, &[n(0), n(0)]).is_err());
    assert!(engine.analyze_lists(id, &[n(1)]).is_err());
    assert!(
        engine
            .analyze_lists(
                id,
                &[OmitGeneratedNumber {
                    editorial: other,
                    paragraph: number(0)
                }]
            )
            .is_err()
    );
    assert!(engine.analyze_lists(id, &[n(999)]).is_err());
    assert_eq!(
        engine
            .analyze_lists(id, &[n(0)])
            .unwrap()
            .value
            .omitted_numbers
            .get(),
        1
    );
}
#[test]
fn losing_a_number_with_an_unknown_level_cannot_seed_a_dependent_sequence() {
    let (e, ed, m) = mapped("uncertain-level", profile());
    let v = e
        .analyze_lists(
            m,
            &[OmitGeneratedNumber {
                editorial: ed,
                paragraph: number(1),
            }],
        )
        .unwrap()
        .value;
    let markers = serde_json::to_value(&v.markers).unwrap();
    assert_eq!(
        markers[1]["disposition"]["diagnostic"]["code"],
        "invalid-list-level"
    );
    assert_eq!(
        markers[2]["disposition"]["diagnostic"]["code"],
        "unknown-numbering-continuation"
    );
    assert_eq!(markers[3]["disposition"]["kind"], "native");
    assert_eq!(markers[4]["disposition"]["kind"], "native");
    assert_eq!(
        markers[5]["disposition"]["diagnostic"]["code"],
        "invalid-list-level"
    );
}
#[test]
fn equal_list_instructions_on_a_second_constituent_do_not_duplicate_the_logical_marker() {
    let mut p = profile();
    let mut other = p.rules[0].clone();
    other.source.name = "Other".into();
    p.rules.push(other);
    let (e, ed, m) = mapped("constituents", p);
    let paragraphs = &e.editorial_document(ed).unwrap().value.paragraphs;
    assert!(paragraphs[0].resolved_paragraph.is_some());
    assert_eq!(
        paragraphs[0].resolved_paragraph,
        paragraphs[1].resolved_paragraph
    );
    let v = e.analyze_lists(m, &[]).unwrap().value;
    v.validate().unwrap();
    assert_eq!(v.markers.len(), 2);
    assert_eq!(v.lists.len(), 1);
    assert_eq!(v.lists[0].items[0].len(), 2);
    assert_eq!(v.lists[0].items.len(), 2);
}

#[test]
fn a_hidden_numbered_paragraph_does_not_imply_the_counter_advanced_once_or_not_at_all() {
    let (e, _, m) = mapped("hidden", profile());
    let v = e.analyze_lists(m, &[]).unwrap().value;
    assert_eq!(v.markers.len(), 5);
    let markers = serde_json::to_value(&v.markers).unwrap();
    assert_eq!(
        markers[1]["disposition"]["diagnostic"]["code"],
        "unknown-numbering-continuation"
    );
    assert_eq!(markers[2]["disposition"]["kind"], "native");
    assert_eq!(
        markers[4]["disposition"]["diagnostic"]["code"],
        "unknown-numbering-continuation"
    );
}

#[test]
fn deleting_the_generated_character_style_requires_a_number_loss_decision() {
    let mut p = profile();
    p.rules[4].target = MappingTarget::Delete;
    let (e, ed, m) = mapped("labels", p);
    assert_eq!(
        e.analyze_lists(m, &[])
            .unwrap()
            .value
            .validate()
            .unwrap_err()
            .code(),
        "deleted-generated-number"
    );
    let v = e
        .analyze_lists(
            m,
            &[OmitGeneratedNumber {
                editorial: ed,
                paragraph: number(0),
            }],
        )
        .unwrap()
        .value;
    assert_eq!(v.omitted_numbers.get(), 1);
    assert_eq!(
        v.validate().unwrap_err().code(),
        "unrepresentable-list-expression"
    );
}

#[test]
fn an_independent_family_needs_its_own_enclosing_list_item() {
    let (e, _, m) = mapped("review-family", profile());
    let v = e.analyze_lists(m, &[]).unwrap().value;
    let err = v.validate().unwrap_err();
    assert_eq!(err.code(), "invalid-list-level");
    let diag = err.diagnostic().unwrap();
    assert_eq!(diag.part.as_deref(), Some("Stories/Book.xml"));
    assert!(diag.locator.is_some());
    assert!(
        v.lists
            .iter()
            .all(|l| l.family.as_deref() != Some("NumberingList/Independent"))
    );
    let mapped = e.mapped_document(m).unwrap().value;
    let top = pandoc::list(&v, 0, &mut |i| {
        Ok(vec![json!({"t":"Para","c":pandoc::prose(&text(mapped,i))})])
    })
    .unwrap();
    assert_eq!(top["c"][1][0].as_array().unwrap().len(), 2);
}

#[test]
fn conflicting_constituents_have_one_disposition_and_one_loss_per_logical_number() {
    let mut p = profile();
    let mut other = p.rules[0].clone();
    other.source.name = "Other".into();
    p.rules.push(other);
    let (e, ed, m) = mapped("review-conflict", p.clone());
    let original = e.editorial_document(ed).unwrap().value;
    let mapped_view = e.mapped_document(m).unwrap().value;
    assert_eq!(
        original.paragraphs[0].resolved_paragraph,
        original.paragraphs[1].resolved_paragraph
    );
    assert_ne!(
        original.paragraphs[1].resolved_paragraph,
        original.paragraphs[2].resolved_paragraph
    );
    assert_eq!(
        [text(mapped_view, number(0)), text(mapped_view, number(1))],
        ["first part", "second part"]
    );
    let before = e.analyze_lists(m, &[]).unwrap().value;
    assert_eq!(
        before.validate().unwrap_err().code(),
        "conflicting-numbering-constituents"
    );
    assert_eq!(before.markers.len(), 2);
    assert_eq!(before.lists.len(), 1);
    assert_eq!(before.lists[0].attributes.unwrap().start, number(8));
    for i in 0..=1 {
        let v = e
            .analyze_lists(
                m,
                &[OmitGeneratedNumber {
                    editorial: ed,
                    paragraph: number(i),
                }],
            )
            .unwrap()
            .value;
        v.validate().unwrap();
        assert_eq!(v.markers.len(), 2);
        assert_eq!(v.omitted_numbers.get(), 1);
        assert_eq!(
            v.markers
                .iter()
                .filter(
                    |marker| original.paragraphs[marker.editorial_paragraph.get() as usize]
                        .resolved_paragraph
                        == Some(number(0))
                )
                .count(),
            1
        );
        let marker = serde_json::to_value(&v.markers[0]).unwrap();
        assert_eq!(marker["disposition"]["scope"], "occurrence");
        assert_eq!(
            marker["disposition"]["diagnostic"]["code"],
            "conflicting-numbering-constituents"
        );
        assert_eq!(marker["counter"], serde_json::Value::Null);
        assert_eq!(marker["properties"]["NumberingStartAt"], "4");
        assert_eq!(
            marker["additionalConstituents"][0]["properties"]["NumberingStartAt"],
            "7"
        );
        assert_eq!(v.lists.len(), 1);
        let list = pandoc::list(&v, 0, &mut |j| {
            Ok(vec![
                json!({"t":"Para","c":pandoc::prose(&text(mapped_view,j))}),
            ])
        })
        .unwrap();
        assert_eq!(list["c"][0][0], 8);
        assert_eq!(
            list["c"][1][0][0]["c"],
            json!([{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"item"}])
        );
    }
    assert!(
        e.analyze_lists(
            m,
            &[
                OmitGeneratedNumber {
                    editorial: ed,
                    paragraph: number(0)
                },
                OmitGeneratedNumber {
                    editorial: ed,
                    paragraph: number(1)
                }
            ]
        )
        .is_err()
    );
    for r in &mut p.rules {
        if matches!(r.target, MappingTarget::NativeList) {
            r.generated_number_policy = GeneratedNumberPolicy::Omit;
        }
    }
    let (e, _, m) = mapped("review-conflict", p);
    let v = e.analyze_lists(m, &[]).unwrap().value;
    v.validate().unwrap();
    assert_eq!(v.markers.len(), 2);
    assert_eq!(v.omitted_numbers.get(), 2);
    assert!(v.lists.is_empty());
}

#[test]
fn a_materialized_heading_cannot_reference_a_counter_from_the_previous_branch() {
    let (e, _, m) = mapped("review-ancestry", profile());
    let v = e.analyze_lists(m, &[]).unwrap().value;
    let error = v.validate().unwrap_err();
    assert_eq!(error.code(), "missing-numbering-level");
    let marker = serde_json::to_value(&v.markers[3]).unwrap();
    assert_eq!(marker["disposition"]["kind"], "unresolved");
    assert_eq!(marker["counter"], 7);
    assert_eq!(
        marker["disposition"]["diagnostic"]["part"],
        "Stories/Book.xml"
    );
    assert_eq!(
        marker["disposition"]["diagnostic"]["locator"],
        marker["source"]["locator"]
    );
    assert_eq!(v.markers[4].counter, Some(number(6)));
}

#[test]
fn materialized_labels_require_only_the_counters_the_expression_references() {
    for target in [MappingTarget::Header { level: 1 }, MappingTarget::Para] {
        let mut p = profile();
        p.rules
            .iter_mut()
            .find(|r| r.source.name == "Title")
            .unwrap()
            .target = target;
        // Both sources have advanced level 1 and skipped level 2 before this level-3 marker.
        let (e, _, m) = mapped("review-ancestry", p.clone());
        let v = e.analyze_lists(m, &[]).unwrap().value;
        assert_eq!(v.validate().unwrap_err().code(), "missing-numbering-level");
        assert_eq!(v.markers[3].counter, Some(number(7)));
        let (e, _, m) = mapped("review-own-counter", p);
        let v = e.analyze_lists(m, &[]).unwrap().value;
        v.validate().unwrap();
        let marker = serde_json::to_value(&v.markers[3]).unwrap();
        assert_eq!(
            marker["disposition"],
            json!({"kind":"materialized","label":"Section 7.","rule":null})
        );
        assert_eq!(marker["counter"], 7);
        assert_eq!(v.markers[4].counter, Some(number(6)));
    }
}

#[test]
fn a_reusable_loss_on_only_one_marker_constituent_requires_a_logical_decision() {
    let mut p = profile();
    let mut other = p.rules[0].clone();
    other.source.name = "Other".into();
    other.generated_number_policy = GeneratedNumberPolicy::Omit;
    p.rules.push(other);
    let (engine, ed, m) = mapped("constituents", p);
    let v = engine.analyze_lists(m, &[]).unwrap().value;
    assert_eq!(
        v.validate().unwrap_err().code(),
        "conflicting-numbering-decisions"
    );
    assert_eq!(v.omitted_numbers.get(), 0);
    let v = engine
        .analyze_lists(
            m,
            &[OmitGeneratedNumber {
                editorial: ed,
                paragraph: number(1),
            }],
        )
        .unwrap()
        .value;
    v.validate().unwrap();
    assert_eq!(v.omitted_numbers.get(), 1);
    assert_eq!(v.markers[1].counter, Some(number(5)));
}

#[test]
fn final_list_ast_owns_preparation_generation_and_refuses_unresolved_markers() {
    let (mut e, _, m) = mapped("structure", profile());
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    assert_eq!(p.model_hash.len(), 64);
    assert_eq!(p.profile_hash.len(), 64);
    assert!(p.math_requests.is_empty());
    let projection = e.to_pandoc(p.id, vec![]).unwrap().value;
    assert_eq!(projection.ast["pandoc-api-version"], json!([1, 23, 1, 1]));
    let blocks = &projection.ast["blocks"];
    assert_eq!(blocks[0]["t"], "OrderedList");
    assert_eq!(blocks[0]["c"][0][0], 4);
    assert_eq!(blocks[0]["c"][1][0][2]["t"], "BulletList");
    assert_eq!(blocks.as_array().unwrap().len(), 4);
    let (mut e, ed, m) = mapped("review-conflict", {
        let mut p = profile();
        let mut r = p.rules[0].clone();
        r.source.name = "Other".into();
        p.rules.push(r);
        p
    });
    assert_eq!(
        e.prepare_pandoc(m, ProjectionTarget::default())
            .unwrap_err()
            .code(),
        "conflicting-numbering-constituents"
    );
    let p = e
        .prepare_pandoc(
            m,
            ProjectionTarget {
                omit_numbers: vec![OmitGeneratedNumber {
                    editorial: ed,
                    paragraph: number(1),
                }],
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let out = e.to_pandoc(p.id, vec![]).unwrap().value;
    assert_eq!(out.ast["blocks"][0]["t"], "Para");
    assert_eq!(out.ast["blocks"][2]["c"][0][0], 8);
    assert_eq!(out.receipt.list_analysis.omitted_numbers.get(), 1);
    e.release_stage(StageRef::Mapped(m)).unwrap();
    assert_eq!(
        e.to_pandoc(p.id, vec![]).unwrap_err().code(),
        "invalid_handle"
    );
}

fn qualified(p: &ProjectionPreparation) -> Vec<MathSupplement> {
    p.math_requests
        .iter()
        .map(|q| MathSupplement {
            preparation: p.id,
            generation: p.generation,
            model_hash: p.model_hash.clone(),
            profile_hash: p.profile_hash.clone(),
            occurrence: q.occurrence.clone(),
            status: MathConversionStatus::Qualified,
            converter: "fixture-mml-tex".into(),
            converter_version: "1".into(),
            tex: if q.occurrence.mode == MathDisplay::Block {
                "y"
            } else {
                "x"
            }
            .into(),
            diagnostics: vec![],
        })
        .collect()
}
fn tagged<'a>(v: &'a serde_json::Value, tag: &str) -> Vec<&'a serde_json::Value> {
    fn visit<'a>(v: &'a serde_json::Value, tag: &str, out: &mut Vec<&'a serde_json::Value>) {
        if v.get("t").and_then(|x| x.as_str()) == Some(tag) {
            out.push(v);
        }
        match v {
            serde_json::Value::Array(a) => {
                for x in a {
                    visit(x, tag, out)
                }
            }
            serde_json::Value::Object(o) => {
                for x in o.values() {
                    visit(x, tag, out)
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    visit(v, tag, &mut out);
    out
}
#[test]
fn rejects_unqualified_math_atomically_and_binds_repeated_native_occurrences() {
    let (mut e, _, m) = named("pandoc-projection-math", MappingProfile::default());
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    assert_eq!(p.math_requests.len(), 4);
    for (i, q) in p.math_requests.iter().enumerate() {
        assert_eq!(
            q.occurrence.mode,
            if i % 2 == 0 {
                MathDisplay::Inline
            } else {
                MathDisplay::Block
            }
        );
        assert_eq!(q.occurrence.mathml_hash.len(), 64);
        assert!(q.mathml.contains("<mi>"));
    }
    assert_eq!(
        p.math_requests[0].occurrence.source,
        p.math_requests[2].occurrence.source
    );
    assert_ne!(
        p.math_requests[0].occurrence.owner,
        p.math_requests[2].occurrence.owner
    );
    assert_eq!(
        e.to_pandoc(p.id, vec![]).unwrap_err().code(),
        "missing_math_supplement"
    );
    let good = qualified(&p);
    let mut duplicate = good.clone();
    duplicate.push(duplicate[0].clone());
    assert_eq!(
        e.to_pandoc(p.id, duplicate).unwrap_err().code(),
        "invalid_math_supplement"
    );
    for mutate in 0..12 {
        let mut v = good.clone();
        let x = &mut v[0];
        match mutate {
            0 => x.status = MathConversionStatus::Failed,
            1 => x.status = MathConversionStatus::TextFallback,
            2 => x.tex.clear(),
            3 => x.tex = "<math><mi>x</mi></math>".into(),
            4 => x.tex = "$x$".into(),
            5 => x.profile_hash.clear(),
            6 => x.model_hash.clear(),
            7 => x.occurrence.mode = MathDisplay::Block,
            8 => x.generation = number(0),
            9 => x.converter_version.clear(),
            10 => x.occurrence.mathml_hash.clear(),
            _ => x.occurrence.boundary = number(0),
        }
        assert_eq!(
            e.to_pandoc(p.id, v).unwrap_err().code(),
            "invalid_math_supplement",
            "case {mutate}"
        );
    }
    let other = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    assert_eq!(
        e.to_pandoc(other.id, good.clone()).unwrap_err().code(),
        "invalid_math_supplement"
    );
    let mut reversed = good;
    reversed.reverse();
    let out = e.to_pandoc(p.id, reversed).unwrap().value;
    assert_eq!(tagged(&out.ast, "Math").len(), 4);
    assert_eq!(
        out.ast["blocks"][0]["c"],
        json!([{"t":"Str","c":"before"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"after"}])
    );
    assert_eq!(
        out.ast["blocks"][1]["c"][0]["c"],
        json!([{"t":"DisplayMath"},"y"])
    );
}
fn families() -> MappingProfile {
    let mut rules = vec![];
    let mut rule = |cat: &str, name: &str, target: serde_json::Value, roles: Vec<&str>| {
        rules.push(json!({"source":{"category":cat,"name":name},"target":target,"roles":roles}))
    };
    for i in 1..=6 {
        rule(
            "paragraph",
            &format!("Heading{i}"),
            json!({"kind":"Header","level":i}),
            vec![],
        );
    }
    for (name, kind, roles) in [
        ("Body", "Para", vec![]),
        ("Plain", "Plain", vec![]),
        ("Quote", "BlockQuote", vec!["epigraph"]),
        ("Lines", "LineBlock", vec![]),
        ("Code", "CodeBlock", vec![]),
        ("Rule", "HorizontalRule", vec![]),
        ("Role", "Div", vec!["epigraph"]),
        ("Meaning", "Para", vec!["meaning"]),
    ] {
        rule("paragraph", name, json!({"kind":kind}), roles);
    }
    rule(
        "paragraph",
        "Term",
        json!({"kind":"DefinitionList","termRole":"term","definitionRole":"meaning"}),
        vec!["term"],
    );
    for k in [
        "Emph",
        "Strong",
        "Underline",
        "Strikeout",
        "Superscript",
        "Subscript",
        "SmallCaps",
        "Code",
    ] {
        rule("character", k, json!({"kind":k}), vec![]);
    }
    for (name, kind) in [
        ("White", "Space"),
        ("Soft", "SoftBreak"),
        ("Hard", "LineBreak"),
    ] {
        rule("character", name, json!({"kind":kind}), vec![]);
    }
    rule(
        "character",
        "Quote",
        json!({"kind":"Quoted","quoteType":"SingleQuote"}),
        vec![],
    );
    rule("character", "Role", json!({"kind":"Span"}), vec!["word"]);
    rule(
        "character",
        "Citation",
        json!({"kind":"Cite","citationAttribute":"CitationKey"}),
        vec![],
    );
    for (cat, kind) in [("paragraph", "RawBlock"), ("character", "RawInline")] {
        rule(
            cat,
            "Raw",
            json!({"kind":kind,"format":"html","adapterVersion":"1"}),
            vec![],
        );
    }
    serde_json::from_value(json!({"roles":["epigraph","word","term","meaning"],"rules":rules}))
        .unwrap()
}
fn family_target(e: &Engine, ed: EditorialId, m: MappedId) -> ProjectionTarget {
    let m = e.mapped_document(m).unwrap().value;
    let find = |text: &str| {
        m.paragraphs
            .iter()
            .find(|p| p.runs.iter().any(|r| r.text == text))
            .unwrap()
            .paragraph
    };
    let rich = ProjectionParagraph {
        editorial: ed,
        paragraph: find("literal"),
    };
    let metadata = [
        (
            "spec".into(),
            ProjectionMetadata::MetaMap(
                [
                    ("flag".into(), ProjectionMetadata::MetaBool(true)),
                    (
                        "string".into(),
                        ProjectionMetadata::MetaString("data".into()),
                    ),
                ]
                .into(),
            ),
        ),
        (
            "values".into(),
            ProjectionMetadata::MetaList(vec![
                ProjectionMetadata::MetaInlines(rich),
                ProjectionMetadata::MetaBlocks(vec![rich]),
            ]),
        ),
    ]
    .into();
    ProjectionTarget {
        metadata,
        definitions: vec![DefinitionRelation {
            editorial: ed,
            term: find("Tree"),
            definitions: vec![find("wood"), find("hierarchy")],
        }],
        raw_contracts: vec![RawContract {
            format: "html".into(),
            adapter_version: "1".into(),
        }],
        ..Default::default()
    }
}
#[test]
fn projects_typed_targets_roles_definitions_citations_raw_and_metadata() {
    let (mut e, ed, m) = named("pandoc-projection-families", families());
    let target = family_target(&e, ed, m);
    let p = e.prepare_pandoc(m, target.clone()).unwrap().value;
    let out = e.to_pandoc(p.id, vec![]).unwrap().value;
    for tag in [
        "Plain",
        "Para",
        "Header",
        "BlockQuote",
        "DefinitionList",
        "LineBlock",
        "CodeBlock",
        "HorizontalRule",
        "Div",
        "Str",
        "Space",
        "SoftBreak",
        "LineBreak",
        "Emph",
        "Strong",
        "Underline",
        "Strikeout",
        "Superscript",
        "Subscript",
        "SmallCaps",
        "Quoted",
        "Code",
        "Cite",
        "Span",
        "RawBlock",
        "RawInline",
        "MetaBool",
        "MetaString",
        "MetaList",
        "MetaMap",
        "MetaInlines",
        "MetaBlocks",
    ] {
        assert!(!tagged(&out.ast, tag).is_empty(), "{tag} absent");
        assert!(
            out.capabilities
                .iter()
                .any(|c| c.construction == tag && c.outputs.len() == 4)
        );
    }
    let headings = tagged(&out.ast, "Header");
    assert_eq!(headings.len(), 6);
    for (i, h) in headings.iter().enumerate() {
        assert_eq!(h["c"][0], i + 1);
        assert_eq!(h["c"][1][0], format!("section-{}", i + 1));
    }
    assert_eq!(tagged(&out.ast, "CodeBlock")[0]["c"][1], "  x\u{2009}y");
    assert_eq!(
        tagged(&out.ast, "LineBlock")[0]["c"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        tagged(&out.ast, "Cite")[0]["c"][0][0]["citationId"],
        "Cité-42"
    );
    assert_eq!(
        tagged(&out.ast, "DefinitionList")[0]["c"][0][1]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for format in [ProjectionFormat::Docx, ProjectionFormat::Odt] {
        let mut bad = target.clone();
        bad.format = format;
        let p = e.prepare_pandoc(m, bad).unwrap().value;
        assert!(e.to_pandoc(p.id, vec![]).is_err());
    }
    let mut bad = target.clone();
    bad.definitions[0].term = bad.definitions[0].definitions[0];
    let p = e.prepare_pandoc(m, bad).unwrap().value;
    let error = e.to_pandoc(p.id, vec![]).unwrap_err();
    assert!(error.diagnostic().unwrap().part.is_some());
    assert!(error.diagnostic().unwrap().locator.is_some());
    let mut bad = target.clone();
    bad.definitions.clear();
    let p = e.prepare_pandoc(m, bad).unwrap().value;
    assert_eq!(
        e.to_pandoc(p.id, vec![]).unwrap_err().code(),
        "invalid_pandoc_relation"
    );
    let (mut e, ed, m) = named("pandoc-projection-no-citation", families());
    let target = family_target(&e, ed, m);
    let p = e.prepare_pandoc(m, target).unwrap().value;
    assert_eq!(
        e.to_pandoc(p.id, vec![]).unwrap_err().code(),
        "invalid_pandoc_relation"
    );
}
#[test]
fn projects_native_table_sections_grid_and_caption() {
    let (mut e, _, m) = named("pandoc-projection-table", MappingProfile::default());
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let out = e.to_pandoc(p.id, vec![]).unwrap().value;
    assert_eq!(out.ast["blocks"].as_array().unwrap().len(), 1);
    let t = &out.ast["blocks"][0];
    assert_eq!(t["t"], "Table");
    let c = &t["c"];
    assert_eq!(tagged(&c[1], "Str")[0]["c"], "grid");
    assert_eq!(c[2].as_array().unwrap().len(), 2);
    assert_eq!(c[3][1][0][1][0][3], 2);
    assert_eq!(c[4][0][3][0][1][0][2], 2);
    assert_eq!(c[4][0][3][0][1].as_array().unwrap().len(), 2);
    assert_eq!(tagged(&c[5], "Str")[0]["c"], "foot");
}

#[test]
fn preflights_placed_resources_and_preserves_visible_placeholders_without_image_bytes() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let name = "pandoc-projection-media";
    let mut l = test_limits();
    l.max_entries = 64.try_into().unwrap();
    l.max_xml_nodes = 2048.try_into().unwrap();
    l.max_expanded_bytes = 60000.try_into().unwrap();
    l.max_artifact_bytes = 4_000_000.try_into().unwrap();
    let mut e = Engine::new();
    let d = e.open(&fixture(name), manifest(name), l).unwrap().value;
    let ed = e
        .build_editorial(d, EditorialProfile::default())
        .unwrap()
        .value;
    let m = e
        .apply_mapping(ed, MappingProfile::default())
        .unwrap()
        .value;
    let bytes = e.editorial_stage_bytes(d).unwrap().value;
    let target = ProjectionTarget::default();
    let needs = e
        .resource_requirements(
            StageRef::Mapped(m),
            OperationSpec::PreparePandoc {
                target: target.clone(),
            },
        )
        .unwrap()
        .value;
    assert_eq!(needs.len(), 1);
    assert_eq!(needs[0].resource_id.0, "valid");
    assert!(matches!(
        e.prepare_pandoc(m, target.clone()),
        Err(EngineError::ResourceRequired(_))
    ));
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, bytes);
    let img = STANDARD
        .decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
        .unwrap();
    e.supply_resource(
        d,
        SuppliedResource {
            generation: d.resource_generation(),
            resource_id: needs[0].resource_id.clone(),
            byte_length: number(img.len() as u64),
            bytes: img.clone(),
        },
    )
    .unwrap();
    let p = e.prepare_pandoc(m, target).unwrap().value;
    assert_eq!(p.resources.len(), 6);
    assert_eq!(
        p.resources
            .iter()
            .map(|r| r.placeholder)
            .collect::<Vec<_>>(),
        vec![
            None,
            None,
            Some(MediaPlaceholder::Ambiguous),
            Some(MediaPlaceholder::Missing),
            Some(MediaPlaceholder::NonEmbeddable),
            Some(MediaPlaceholder::Budget)
        ]
    );
    assert_eq!(p.resources[0].bytes.as_ref(), Some(&img));
    assert!(p.resources[1].bytes.is_none());
    assert!(matches!(&p.resources[1].origin,Some(MediaOrigin::Manifest(id)) if id.0=="valid"));
    let out = e.to_pandoc(p.id, vec![]).unwrap().value;
    assert_eq!(tagged(&out.ast, "Image").len(), 2);
    let figs = tagged(&out.ast, "Figure");
    assert_eq!(figs.len(), 6);
    for (i, f) in figs.iter().enumerate() {
        assert_eq!(tagged(&f["c"][1], "Str")[0]["c"], format!("caption-{i}"));
        assert!(f["c"][2].to_string().contains(&format!("alt-{i}")));
    }
    for r in &p.resources[2..] {
        assert!(r.path.is_none() && r.sha256.is_none() && r.bytes.is_none());
    }
    assert!(!out.ast.to_string().contains("asset:"));
}

#[test]
fn closed_native_notes_links_and_equations_keep_their_source_relationships() {
    let mut profile:MappingProfile=serde_json::from_value(json!({"rules":[
        {"source":{"category":"paragraph","name":"Body"},"target":{"kind":"Para"}},
        {"source":{"category":"paragraph","name":"Opening"},"target":{"kind":"Para"}},
        {"source":{"category":"character","groupPath":["Works"],"name":"Accent"},"target":{"kind":"Emph"}},
        {"source":{"category":"character","name":"Lead"},"target":{"kind":"Neutral"}},
        {"source":{"category":"character","name":"Initial"},"target":{"kind":"Neutral"}},
        {"source":{"category":"character","name":"Code"},"target":{"kind":"Code"}}
    ]})).unwrap();
    let (mut e, ed, m) = named("editorial-relations", profile.clone());
    let target = ProjectionTarget {
        unavailable_resources: [(ResourceId("picture".into()), MediaPlaceholder::Missing)].into(),
        ..Default::default()
    };
    // The second field contains a namespace-free fragment. Converters require namespaced MathML.
    assert_eq!(
        e.prepare_pandoc(m, target.clone()).unwrap_err().code(),
        "invalid_math_field"
    );
    profile
        .rules
        .iter_mut()
        .find(|r| r.source.name == "Code")
        .unwrap()
        .target = MappingTarget::Delete;
    let m = e.apply_mapping(ed, profile).unwrap().value;
    let p = e.prepare_pandoc(m, target).unwrap().value;
    let out = e.to_pandoc(p.id, qualified(&p)).unwrap().value;
    let notes = tagged(&out.ast, "Note");
    assert_eq!(notes.len(), 1);
    assert_eq!(tagged(notes[0], "Str")[0]["c"], "foot\u{202f}one");
    assert!(
        out.receipt
            .paragraphs
            .iter()
            .any(|p| p.note == Some(NoteKind::Footnote))
    );
    let links = tagged(&out.ast, "Link");
    assert!(
        links
            .iter()
            .any(|v| v["c"][2][0] == "https://example.test/a\u{2009}b")
    );
    assert!(
        links
            .iter()
            .any(|v| v["c"][2][0] == "#ParagraphDestination/target")
    );
    assert!(
        tagged(&out.ast, "Span")
            .iter()
            .any(|v| v["c"][0][0] == "ParagraphDestination/target")
    );
    assert_eq!(tagged(&out.ast, "Math").len(), 1);
    assert_eq!(tagged(&out.ast, "Table").len(), 1);
    assert_eq!(tagged(&out.ast, "Figure").len(), 1);
    assert_eq!(tagged(&out.ast, "LineBreak").len(), 1);
}
#[test]
fn preparation_quota_releases_subtrees_and_recovers_without_source_mutation() {
    let name = "pandoc-list-structure";
    let source = fixture(name);
    let mut l = test_limits();
    l.max_xml_nodes = 4096.try_into().unwrap();
    l.max_artifact_bytes = 160_000.try_into().unwrap();
    let mut e = Engine::new();
    let d = e.open(&source, vec![], l).unwrap().value;
    let ed = e
        .build_editorial(d, EditorialProfile::default())
        .unwrap()
        .value;
    let m = e.apply_mapping(ed, profile()).unwrap().value;
    let base = e.editorial_stage_bytes(d).unwrap().value;
    let target = ProjectionTarget {
        metadata: [(
            "value".into(),
            ProjectionMetadata::MetaString("a".repeat(4096)),
        )]
        .into(),
        ..Default::default()
    };
    let mut live = vec![];
    loop {
        let before = e.editorial_stage_bytes(d).unwrap().value;
        match e.prepare_pandoc(m, target.clone()) {
            Ok(out) => live.push(out.value.id),
            Err(err) => {
                assert_eq!(err.code(), "limit_exceeded");
                assert_eq!(e.editorial_stage_bytes(d).unwrap().value, before);
                break;
            }
        }
    }
    assert!(live.len() > 1);
    let old = live.pop().unwrap();
    e.release_stage(StageRef::Preparation(old)).unwrap();
    assert!(e.to_pandoc(old, vec![]).is_err());
    let fresh = e.prepare_pandoc(m, target).unwrap().value;
    assert_ne!(fresh.id, old);
    for id in live {
        e.release_stage(StageRef::Preparation(id)).unwrap();
    }
    assert_eq!(
        e.to_pandoc(fresh.id, vec![]).unwrap().value.ast["meta"]["value"]["c"]
            .as_str()
            .unwrap()
            .len(),
        4096
    );
    e.release_stage(StageRef::Preparation(fresh.id)).unwrap();
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, base);
    assert_eq!(e.source_bytes(d).unwrap().value, source);
}
#[test]
fn endnotes_and_page_item_links_follow_the_resolved_native_chain() {
    let (mut e, _, m) = named("pandoc-projection-relations", MappingProfile::default());
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let out = e.to_pandoc(p.id, qualified(&p)).unwrap().value;
    let notes = tagged(&out.ast, "Note");
    assert_eq!(notes.len(), 2);
    assert_eq!(tagged(notes[0], "Str")[0]["c"], "end");
    assert_eq!(tagged(notes[1], "Str")[0]["c"], "foot");
    for kind in [NoteKind::Endnote, NoteKind::Footnote] {
        assert!(out.receipt.paragraphs.iter().any(|v| v.note == Some(kind)));
    }
    let links = tagged(&out.ast, "Link");
    assert_eq!(links.len(), 2);
    assert!(
        links
            .iter()
            .all(|v| v["c"][2][0] == "https://example.test/étude")
    );
    assert_eq!(tagged(links[0], "Math").len(), 1);
    assert!(links[1]["c"][1].to_string().contains("lost.png"));
}

#[test]
fn embedded_equations_use_the_native_converter_and_refuse_corrupt_source() {
    let (mut e, _, m) = named("pandoc-projection-wmf", MappingProfile::default());
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    assert_eq!(p.math_requests.len(), 1);
    let q = &p.math_requests[0];
    assert_eq!(q.source_kind, MathSourceKind::EmbeddedWmf);
    assert!(q.occurrence.resolved_field.is_none());
    assert!(p.resources.is_empty());
    assert!(q.mathml.contains("math"));
    let ast = e.to_pandoc(p.id, qualified(&p)).unwrap().value.ast;
    assert_eq!(tagged(&ast, "Math").len(), 1);
    assert!(tagged(&ast, "Image").is_empty());
    let (mut e, _, m) = named("pandoc-projection-bad-wmf", MappingProfile::default());
    assert_eq!(
        e.prepare_pandoc(m, ProjectionTarget::default())
            .unwrap_err()
            .code(),
        "invalid_math_field"
    );
}
#[test]
fn retained_source_tagging_groups_real_paragraphs_and_preserves_semantic_attributes() {
    let (mut e, _, m) = selected(
        "pandoc-projection-tags",
        MappingProfile::default(),
        EditorialProfile {
            keep_source_tagging: true,
            ..Default::default()
        },
    );
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let out = e.to_pandoc(p.id, vec![]).unwrap().value;
    assert_eq!(out.ast["blocks"].as_array().unwrap().len(), 1);
    let div = &out.ast["blocks"][0];
    assert_eq!(div["t"], "Div");
    assert_eq!(div["c"][0][0], "partie-É");
    assert_eq!(div["c"][1].as_array().unwrap().len(), 2);
    let span = tagged(div, "Span")[0];
    assert_eq!(span["c"][0][1], json!(["author"]));
    assert!(
        span["c"][0][2]
            .as_array()
            .unwrap()
            .contains(&json!(["lang", "fr"]))
    );
}

#[test]
fn consecutive_link_fragments_group_by_native_source_independently_of_href() {
    let (mut e, _, m) = named("pandoc-projection-linked-runs", MappingProfile::default());
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let ast = e.to_pandoc(p.id, vec![]).unwrap().value.ast;
    let links = tagged(&ast, "Link");
    assert_eq!(links.len(), 2);
    assert_eq!(tagged(links[0], "Str").len(), 2);
    assert_eq!(links[1]["c"][1][0]["c"], "third");
}

#[test]
fn final_projection_keeps_generated_label_style_and_neutralized_authored_text() {
    let mut profile = profile();
    profile.rules[0].generated_number_policy = GeneratedNumberPolicy::Materialize;
    let (mut e, _, m) = mapped("labels", profile);
    let prep = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let out = e.to_pandoc(prep.id, vec![]).unwrap().value;
    let h = tagged(&out.ast, "Header")[0];
    let label = tagged(h, "Strong")[0];
    assert_eq!(tagged(label, "Str")[0]["c"], "Chapter");
    assert_eq!(tagged(label, "Str")[1]["c"], "IV.\t");
    assert_eq!(out.receipt.list_analysis.neutralized_bullets.get(), 1);
    assert_eq!(
        tagged(&out.ast, "Str")
            .iter()
            .filter(|n| n["c"] == "•")
            .count(),
        1
    );
}
#[test]
fn structural_inline_targets_require_their_native_occurrence() {
    for target in [
        MappingTarget::Link,
        MappingTarget::Note,
        MappingTarget::Math,
        MappingTarget::Image,
    ] {
        let mut p = families();
        p.rules
            .iter_mut()
            .find(|r| r.source.name == "Citation")
            .unwrap()
            .target = target;
        let (mut e, ed, m) = named("pandoc-projection-families", p);
        let t = family_target(&e, ed, m);
        let prep = e.prepare_pandoc(m, t).unwrap().value;
        let err = e.to_pandoc(prep.id, vec![]).unwrap_err();
        assert_eq!(err.code(), "invalid_pandoc_relation");
        assert!(err.diagnostic().unwrap().locator.is_some());
    }
}

#[test]
fn inline_positioned_native_image_keeps_its_authored_text_neighbors() {
    let (mut e, _, m) = named("pandoc-projection-inline-image", MappingProfile::default());
    let prep = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let out = e.to_pandoc(prep.id, vec![]).unwrap().value;
    let b = out.ast["blocks"].as_array().unwrap();
    assert_eq!(b.len(), 1);
    assert_eq!(b[0]["t"], "Para");
    assert_eq!(b[0]["c"][0]["c"], "left");
    assert_eq!(b[0]["c"][1]["t"], "Image");
    assert_eq!(b[0]["c"][2]["c"], "right");
}

#[test]
fn model_hash_distinguishes_native_resource_matches_with_the_same_idml_and_profile() {
    let name = "pandoc-projection-relations";
    let (mut first, _, m) = named(name, MappingProfile::default());
    let p = first
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let mut l = test_limits();
    l.max_xml_nodes = 2048.try_into().unwrap();
    l.max_artifact_bytes = 4_000_000.try_into().unwrap();
    let mut second = Engine::new();
    let doc = second
        .open(
            &fixture(name),
            vec![ResourceEntry {
                resource_id: ResourceId("supplied".into()),
                relative_path: "Links/lost.png".into(),
                byte_length: number(9000),
                sha256: None,
            }],
            l,
        )
        .unwrap()
        .value;
    let ed = second
        .build_editorial(doc, EditorialProfile::default())
        .unwrap()
        .value;
    let m = second
        .apply_mapping(ed, MappingProfile::default())
        .unwrap()
        .value;
    let other = second
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    assert_eq!(p.resources[0].placeholder, Some(MediaPlaceholder::Missing));
    assert_eq!(
        other.resources[0].placeholder,
        Some(MediaPlaceholder::Budget)
    );
    assert_ne!(p.model_hash, other.model_hash);
    assert_eq!(p.profile_hash, other.profile_hash);
}

#[test]
fn review_rejects_mathml_elements_and_fragments_but_accepts_tex_comparisons() {
    let (mut e, _, m) = named("pandoc-projection-math", MappingProfile::default());
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    for tex in [
        "<mrow><mi>x</mi></mrow>",
        "<m:mi xmlns:m='http://www.w3.org/1998/Math/MathML'>x</m:mi>",
        "<mi>x</mi><mo>+</mo><mi>y</mi>",
    ] {
        let mut xs = qualified(&p);
        xs[0].tex = tex.into();
        assert_eq!(
            e.to_pandoc(p.id, xs)
                .err()
                .map(|e| e.code().to_owned())
                .as_deref(),
            Some("invalid_math_supplement"),
            "{tex}"
        );
    }
    for tex in ["x<math", "x<y>z", r"a \le b < c", "x<math+y:math"] {
        let mut xs = qualified(&p);
        xs[0].tex = tex.into();
        let ast = e.to_pandoc(p.id, xs).unwrap().value.ast;
        assert_eq!(tagged(&ast, "Math")[0]["c"][1], tex);
    }
}

#[test]
fn review_math_obeys_its_placed_character_rule() {
    let p = serde_json::from_value(json!({"rules": [{
        "source": {"category": "character", "name": "Formula"},
        "target": {"kind": "Strong"}
    }]}))
    .unwrap();
    let (mut e, _, m) = named("pandoc-review-math", p);
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let out = e.to_pandoc(p.id, qualified(&p)).unwrap().value;
    let receipt = serde_json::to_value(&out.receipt).unwrap();
    assert_eq!(
        receipt["mathFieldRules"]
            .as_object()
            .expect("retained field rule bindings")
            .len(),
        2
    );
    let blocks = out.ast["blocks"].as_array().unwrap();
    for i in [0, 2] {
        let wrapped = tagged(&blocks[i], "Strong");
        assert_eq!(wrapped.iter().flat_map(|s| tagged(s, "Math")).count(), 1);
        assert_eq!(tagged(&blocks[i], "Math").len(), 1);
    }
    assert!(tagged(&blocks[1], "Strong").is_empty());
}

#[test]
fn review_native_table_and_figure_apply_block_roles_and_validate_object_mappings() {
    for (case, kind) in [("table", "Table"), ("figure", "Figure")] {
        for target in ["Neutral", "Note"] {
            let profile = serde_json::from_value(json!({
                "roles": ["ledger"],
                "rules": [
                    {"source": {"category": "paragraph", "name": "ObjectBlock"}, "target": {"kind": kind}, "roles": ["ledger"]},
                    {"source": {"category": "character", "name": "Object"}, "target": {"kind": target}}
                ]
            })).unwrap();
            let (mut e, _, m) = named(&format!("pandoc-review-{case}"), profile);
            let p = e
                .prepare_pandoc(m, ProjectionTarget::default())
                .unwrap()
                .value;
            let out = e.to_pandoc(p.id, vec![]);
            if target == "Note" {
                let err = out.unwrap_err();
                assert_eq!(err.code(), "invalid_pandoc_relation");
                assert!(err.diagnostic().unwrap().locator.is_some());
            } else {
                let ast = out.unwrap().value.ast;
                let n = tagged(&ast, kind)[0];
                assert_eq!(n["c"][0][1], json!(["ledger"]));
            }
        }
    }
}

#[test]
fn graphic_mapping_preserves_admitted_images_and_visible_missing_resources() {
    for block in ["Figure", "Para"] {
        let (prep, result) = project_mapped_graphic("pandoc-review-figure", block, "Image");
        assert_eq!(prep.resources[0].placeholder, None);
        assert!(prep.resources[0].bytes.is_some());
        let ast = result.unwrap().value.ast;
        assert_eq!(ast["blocks"][0]["t"], block);
        let images = tagged(&ast, "Image");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0]["c"][1], json!([{"t": "Str", "c": "glyph"}]));
        assert_eq!(images[0]["c"][2][0], "Links/small.gif");

        for target in ["Neutral", "Image"] {
            let (prep, result) =
                project_mapped_graphic("pandoc-review-missing-figure", block, target);
            let resource = &prep.resources[0];
            assert_eq!(resource.source.native_id.as_deref(), Some("g"));
            assert_eq!(
                resource.original_reference.as_deref(),
                Some("../Links/lost.gif")
            );
            assert_eq!(resource.alternative.as_deref(), Some("glyph"));
            assert_eq!(resource.placeholder, Some(MediaPlaceholder::Missing));
            assert!(
                resource.path.is_none() && resource.bytes.is_none() && resource.sha256.is_none()
            );
            let ast = result.unwrap().value.ast;
            assert_eq!(ast["blocks"][0]["t"], block);
            assert!(tagged(&ast, "Image").is_empty());
            let spans = tagged(&ast, "Span");
            assert_eq!(spans.len(), 1);
            assert_eq!(spans[0]["c"][0][1], json!(["illustration"]));
            let visible = tagged(spans[0], "Str")
                .into_iter()
                .map(|n| n["c"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join(" ");
            for required in ["missing", "../Links/lost.gif", "glyph"] {
                assert!(visible.contains(required), "{visible}");
            }
        }
    }
}

#[test]
fn graphic_mapping_rejects_literal_code_for_present_and_missing_graphics() {
    for block in ["Figure", "Para"] {
        for name in ["pandoc-review-figure", "pandoc-review-missing-figure"] {
            let (_, result) = project_mapped_graphic(name, block, "Code");
            let err = result.expect_err("a native graphic cannot become literal Code");
            assert_eq!(err.code(), "invalid_pandoc_relation");
            assert!(err.diagnostic().unwrap().locator.is_some());
        }
    }
}

#[test]
fn graphic_mapping_keeps_the_authored_caption_of_a_missing_figure() {
    let (prep, result) =
        project_mapped_graphic("pandoc-review-missing-captioned-figure", "Figure", "Image");
    assert!(prep.resources[0].caption_node.is_some());
    let ast = result.unwrap().value.ast;
    let figure = &ast["blocks"][0];
    assert_eq!(figure["t"], "Figure");
    assert_eq!(figure["c"][0][0], "glyph");
    let caption = tagged(&figure["c"][1], "Str");
    assert_eq!(
        caption.iter().map(|n| &n["c"]).collect::<Vec<_>>(),
        ["Printed", "caption"]
    );
    assert!(
        tagged(&figure["c"][2], "Str")
            .iter()
            .any(|n| n["c"] == "../Links/lost.gif")
    );
}

fn project_mapped_graphic(
    name: &str,
    block: &str,
    target: &str,
) -> (ProjectionPreparation, EngineResult<PandocProjection>) {
    let profile = serde_json::from_value(json!({"roles": ["illustration"], "rules": [
        {"source": {"category": "paragraph", "name": "ObjectBlock"}, "target": {"kind": block}},
        {"source": {"category": "character", "name": "Object"}, "target": {"kind": target}, "roles": ["illustration"]}
    ]}))
    .unwrap();
    let (mut engine, _, mapped) = named(name, profile);
    let prep = engine
        .prepare_pandoc(mapped, ProjectionTarget::default())
        .unwrap()
        .value;
    let result = engine.to_pandoc(prep.id, vec![]);
    (prep, result)
}

#[test]
fn review_recognizes_wmf_carriers_and_preserves_ordinary_drawings_as_media() {
    for name in ["pandoc-review-drawing", "pandoc-review-labelled-drawing"] {
        let (mut e, _, m) = named(name, MappingProfile::default());
        let p = e
            .prepare_pandoc(m, ProjectionTarget::default())
            .unwrap()
            .value;
        assert!(p.math_requests.is_empty());
        assert_eq!(p.resources.len(), 1);
        let resource = &p.resources[0];
        assert!(matches!(resource.origin, Some(MediaOrigin::Embedded(_))));
        assert_eq!(resource.placeholder, Some(MediaPlaceholder::NonEmbeddable));
        assert_eq!(resource.source.native_id.as_deref(), Some("metafile"));
        let out = e.to_pandoc(p.id, vec![]).unwrap().value;
        assert!(out.ast.to_string().contains("unsupported"));
        assert!(tagged(&out.ast, "Str").iter().any(|n| n["c"] == "WMF"));
    }
    let (mut e, _, m) = named("pandoc-review-broken-equation", MappingProfile::default());
    let err = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap_err();
    assert_eq!(err.code(), "truncated_mtef");
    assert!(err.diagnostic().unwrap().locator.is_some());
}

#[test]
fn review_wraps_one_contiguous_source_xml_occurrence_and_keeps_equal_neighbors_distinct() {
    let p = serde_json::from_value(json!({"rules": [{
        "source": {"category": "character", "name": "Marked"},
        "target": {"kind": "Strong"}
    }]}))
    .unwrap();
    let (mut e, _, m) = selected(
        "pandoc-review-tags",
        p,
        EditorialProfile {
            keep_source_tagging: true,
            ..Default::default()
        },
    );
    let prep = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let ast = e.to_pandoc(prep.id, vec![]).unwrap().value.ast;
    let spans = tagged(&ast, "Span");
    let ids: Vec<_> = spans.iter().filter(|n| n["c"][0][0] == "word-id").collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        tagged(ids[0], "Str")
            .iter()
            .map(|v| v["c"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["nom", "écrit"]
    );
    assert_eq!(tagged(ids[0], "Strong").len(), 1);
    assert_eq!(
        spans
            .iter()
            .filter(|n| n["c"][0][1] == json!(["same"]))
            .count(),
        2
    );
}

#[test]
fn review_reports_the_retained_native_index_placement_and_its_resolved_topic() {
    let (mut e, ed, m) = named("pandoc-review-index", MappingProfile::default());
    let graph = &e
        .editorial_document(ed)
        .unwrap()
        .value
        .resolved
        .reference_graph;
    let edge = graph
        .edges
        .iter()
        .find(|e| e.usage == ReferenceUse::IndexPlacement)
        .unwrap();
    let ReferenceTarget::Internal { node } = edge.target else {
        panic!("fixture topic must resolve")
    };
    let topic = graph.nodes[&node].identity.clone();
    let p = e
        .prepare_pandoc(m, ProjectionTarget::default())
        .unwrap()
        .value;
    let out = e.to_pandoc(p.id, vec![]).unwrap().value;
    let receipt = serde_json::to_value(&out.receipt).unwrap();
    let refs = receipt["indexPlacements"]
        .as_array()
        .expect("native index receipt");
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0]["source"]["nativeId"], "placement");
    assert_eq!(refs[0]["topic"]["nativeId"], "TopicnInk");
    assert_eq!(refs[0]["topicIdentity"], topic);
    assert_eq!(refs[0]["topicName"], "Ink");
    assert_eq!(refs[0]["relationship"], "indexPlacement");
    assert!(refs[0]["placement"].is_number());
    let cap = out
        .capabilities
        .iter()
        .find(|c| c.construction == "IndexPlacement")
        .unwrap();
    assert_eq!(cap.ast, ProjectionRepresentation::MetadataRetained);
    assert!(
        cap.outputs
            .values()
            .all(|x| x.representation == ProjectionRepresentation::NotProjected)
    );
}

#[test]
fn review_budgets_repeated_resolved_media_identities_and_reuses_the_open_manifest_index() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let source = fixture("pandoc-review-budget");
    let bytes = STANDARD
        .decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
        .unwrap();
    for (id_len, path_len) in [(4, 4), (14000, 4), (4, 14000)] {
        let id = ResourceId("i".repeat(id_len));
        let mut manifest: Vec<_> = (0..1800)
            .map(|i| ResourceEntry {
                resource_id: ResourceId(format!("unused{i}")),
                relative_path: format!("unselected/{i}.gif"),
                byte_length: number(1),
                sha256: None,
            })
            .collect();
        manifest.push(ResourceEntry {
            resource_id: id.clone(),
            relative_path: format!("{}/found.gif", "p".repeat(path_len)),
            byte_length: number(bytes.len() as u64),
            sha256: None,
        });
        let mut l = test_limits();
        l.max_entries = 2048.try_into().unwrap();
        l.max_xml_nodes = 4096.try_into().unwrap();
        l.max_part_bytes = 20000.try_into().unwrap();
        l.max_expanded_bytes = 64000.try_into().unwrap();
        l.max_artifact_bytes = 4_000_000.try_into().unwrap();
        let mut e = Engine::new();
        let d = e.open(&source, manifest, l).unwrap().value;
        let ed = e.build_editorial(d, Default::default()).unwrap().value;
        let m = e.apply_mapping(ed, Default::default()).unwrap().value;
        e.supply_resource(
            d,
            SuppliedResource {
                generation: d.resource_generation(),
                resource_id: id,
                byte_length: number(bytes.len() as u64),
                bytes: bytes.clone(),
            },
        )
        .unwrap();
        let before = e.editorial_stage_bytes(d).unwrap().value;
        let padding = 4_000_000 - before.get() as usize - 55_000;
        let target = ProjectionTarget {
            metadata: [(
                "payload".into(),
                ProjectionMetadata::MetaString("x".repeat(padding)),
            )]
            .into(),
            ..Default::default()
        };
        let operation = OperationSpec::PreparePandoc {
            target: target.clone(),
        };
        // Preflight exercises real construction without the later retained/output-serialization check.
        let probed = e.resource_requirements(StageRef::Mapped(m), operation);
        if id_len + path_len > 8 {
            let err = probed.unwrap_err();
            assert_eq!(
                err.code(),
                "limit_exceeded",
                "resolved lengths {id_len}/{path_len}"
            );
            assert!(err.diagnostic().unwrap().message.contains("construction"));
            let err = e.prepare_pandoc(m, target).unwrap_err();
            assert_eq!(err.code(), "limit_exceeded");
            assert!(err.diagnostic().unwrap().message.contains("construction"));
        } else {
            assert!(probed.unwrap().value.is_empty());
        }
        assert_eq!(e.editorial_stage_bytes(d).unwrap().value, before);
        let retry = e.prepare_pandoc(m, Default::default()).unwrap().value;
        assert_eq!(retry.resources.len(), 8);
        assert!(retry.resources.iter().all(|r| r.placeholder.is_none()));
        e.release_stage(StageRef::Preparation(retry.id)).unwrap();
        assert_eq!(e.editorial_stage_bytes(d).unwrap().value, before);
        assert_eq!(e.source_bytes(d).unwrap().value, source);
    }
}

#[test]
fn scoped_reviewed_math_and_image_remain_meaningful_link_labels() {
    let (mut e, ed, _) = named("pandoc-policy-reviewed-media", MappingProfile::default());
    for references in [ReferencePolicy::KeepText, ReferencePolicy::Strict] {
        let m = e
            .apply_mapping_with(
                ed,
                MappingRequest {
                    profile: MappingProfile::default(),
                    references,
                },
            )
            .unwrap()
            .value;
        let p = e
            .prepare_pandoc(m, ProjectionTarget::default())
            .unwrap()
            .value;
        let out = e.to_pandoc(p.id, qualified(&p)).unwrap();
        assert!(out.diagnostics.is_empty());
        let links = tagged(&out.value.ast, "Link");
        assert_eq!(links.len(), 2);
        assert_eq!(tagged(links[0], "Math").len(), 1);
        assert_eq!(tagged(links[1], "Image").len(), 1);
    }
}
