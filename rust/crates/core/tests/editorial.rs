mod support;
use idmlflow_core::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use support::{fixture, manifest, test_limits};

fn limits() -> Limits {
    let mut l = test_limits();
    l.max_entries = 256.try_into().unwrap();
    l.max_package_bytes = 2_000_000.try_into().unwrap();
    l.max_expanded_bytes = 4_000_000.try_into().unwrap();
    l.max_part_bytes = 2_000_000.try_into().unwrap();
    l.max_xml_depth = 128.try_into().unwrap();
    l.max_xml_nodes = 100_000.try_into().unwrap();
    l.max_xml_text_bytes = 2_000_000.try_into().unwrap();
    l.max_artifact_bytes = 30_000_000.try_into().unwrap();
    l
}
fn open(name: &str) -> (Engine, DocumentId) {
    let mut e = Engine::new();
    let id = e
        .open(&fixture(name), manifest(name), limits())
        .unwrap()
        .value;
    (e, id)
}
fn profile() -> MappingProfile {
    let mut rules = vec![];
    for (category, group, name, target) in [
        ("paragraph", None, "Native cap", "Para"),
        ("character", None, "Native initial", "Emph"),
        ("paragraph", None, "Body", "Neutral"),
        ("paragraph", None, "Opening", "Para"),
        ("character", Some("Works"), "Accent", "Emph"),
        ("character", Some("Terms"), "Accent", "Emph"),
        ("character", None, "Initial", "Strong"),
        ("character", None, "Lead", "Span"),
        ("character", None, "Code", "Code"),
    ] {
        rules.push(json!({"source":{"category":category,"groupPath":group.into_iter().collect::<Vec<_>>(),"name":name},"target":{"kind":target}}));
    }
    let op=serde_json::from_value::<OperationSpec>(json!({"operation":"applyMapping","profile":{"profileVersion":1,"name":"Edition","rules":rules}})).unwrap();
    let OperationSpec::ApplyMapping { profile } = op else {
        panic!("wrong operation")
    };
    profile
}
fn text(p: &MappedParagraph) -> String {
    p.runs.iter().map(|r| r.text.as_str()).collect()
}
#[test]
fn maps_named_styles_after_selection_and_native_resolution() {
    for (case, ids) in [
        ("editorial-selection", ["cs1", "cs2"]),
        ("editorial-second-book", ["other1", "other2"]),
    ] {
        let (mut e, doc) = open(case);
        let source_hash = e.package_metadata(doc).unwrap().value.source_hash.clone();
        let stage = e
            .build_editorial(doc, EditorialProfile::default())
            .unwrap()
            .value;
        let ed = e.editorial_document(stage).unwrap().value;
        assert_eq!(ed.resolved.options.entrypoint, "P001");
        let used: Vec<_> = ed
            .used_styles
            .iter()
            .map(|s| s.native_id.as_str())
            .collect();
        for id in [
            ids[0],
            ids[1],
            "pDrop",
            "pBody",
            "csNativeCap",
            "csCap",
            "csLead",
            "csCode",
        ] {
            assert!(used.contains(&id), "missing {id} in {used:?}");
        }
        assert!(!used.contains(&"csMarker") && !used.contains(&"csExcluded"));
        let cap = ed
            .paragraphs
            .iter()
            .find(|p| p.style.as_ref().is_some_and(|k| k.native_id == "pCap"))
            .unwrap();
        assert_eq!(
            cap.runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["Àb", "cd"]
        );
        assert_eq!(cap.runs[0].styles[1].native_id, "csNativeCap");
        assert_eq!(cap.runs[0].styles[0].native_id, ids[0]);
        let counts = |reason| {
            ed.events
                .iter()
                .filter(|ev| ev.reason == reason)
                .map(|ev| ev.text_scalars.get())
                .collect::<Vec<_>>()
        };
        assert_eq!(counts("mixed-layer-visibility"), [5]);
        assert_eq!(counts("hidden-condition"), [6]);
        assert_eq!(counts("deleted-text"), [7]);
        assert_eq!(counts("revision-note"), [6]);
        assert_eq!(counts("unreached-story"), [7]);
        assert_eq!(counts("ignored-graphical-override"), [0]);
        assert_eq!(counts("removed-feff"), [1, 1]);
        assert_eq!(ed.paragraphs[0].list_properties["NumberingStartAt"], "4");
        assert_eq!(
            ed.paragraphs[0].list_properties["NumberingCharacterStyle"],
            "csMarker"
        );
        let used_runs: Vec<_> = ed.paragraphs[0]
            .runs
            .iter()
            .map(|r| r.styles[0].native_id.as_str())
            .collect();
        assert_eq!(used_runs, ids);
        let mut incomplete = profile();
        incomplete.rules.retain(|r| r.source.name != "Initial");
        let err = e.apply_mapping(stage, incomplete).unwrap_err();
        assert_eq!(err.code(), "unmapped");
        assert!(err.diagnostic().unwrap().locator.is_some());
        let mapped = e.apply_mapping(stage, profile()).unwrap().value;
        let result = e.mapped_document(mapped).unwrap().value;
        assert_eq!(text(&result.paragraphs[0]), "mot\u{202f};\u{ad}");
        assert_eq!(text(&result.paragraphs[1]), "First word");
        assert_eq!(
            text(&result.paragraphs[2]),
            "code\u{2009}here123\u{202f}456"
        );
        let rs = &result.paragraphs[0].runs;
        assert_ne!(rs[0].rules, rs[1].rules);
        for r in rs {
            assert_eq!(
                result.profile.rules[r.rules[0].get() as usize].target,
                MappingTarget::Emph
            );
        }
        let substitutions: Vec<_> = result
            .events
            .iter()
            .filter(|v| v.reason == "indesign-thin-to-nnbsp-v1")
            .collect();
        assert_eq!(substitutions.len(), 3);
        let nested = result
            .paragraphs
            .iter()
            .find(|p| text(p) == "ab\u{202f}cd")
            .unwrap();
        let lead = &nested.runs[0];
        assert_eq!(lead.text, "ab\u{202f}");
        assert_eq!(
            result.profile.rules[lead.rules[0].get() as usize]
                .source
                .name,
            "Lead"
        );
        assert!(nested.runs[1].rules.is_empty());
        assert_eq!(substitutions.last().unwrap().offsets[0].get(), 3);
        let bytes = e.editorial_stage_bytes(doc).unwrap().value;
        let mut live = mapped;
        let mut previous_preparation = None;
        for i in 0..100 {
            let mut changed = profile();
            changed.name = format!("Edit-{i:02}");
            let target = if i % 2 == 0 {
                MappingTarget::Span
            } else {
                MappingTarget::Emph
            };
            changed
                .rules
                .iter_mut()
                .find(|r| r.source.group_path == ["Works"])
                .unwrap()
                .target = target.clone();
            let next = e.apply_mapping(stage, changed).unwrap().value;
            let result = e.mapped_document(next).unwrap().value;
            let applied = result.paragraphs[0].runs[0].rules[0].get() as usize;
            assert_eq!(result.profile.rules[applied].target, target);
            assert!(e.editorial_stage_bytes(doc).unwrap().value > bytes);
            e.release_stage(StageRef::Mapped(live)).unwrap();
            assert_eq!(
                e.mapped_document(live).unwrap_err().code(),
                "invalid_handle"
            );
            if let Some(id) = previous_preparation {
                assert_eq!(
                    e.to_pandoc(id, vec![]).unwrap_err().code(),
                    "invalid_handle"
                );
            }
            live = next;
            assert_eq!(
                e.editorial_stage_bytes(doc).unwrap().value.get(),
                bytes.get()
            );
            let target = ProjectionTarget {
                omit_numbers: vec![OmitGeneratedNumber {
                    editorial: stage,
                    paragraph: 0.try_into().unwrap(),
                }],
                ..ProjectionTarget::default()
            };
            let p = e.prepare_pandoc(next, target).unwrap().value;
            let ast = e.to_pandoc(p.id, vec![]).unwrap().value.ast;
            assert!(ast["blocks"].as_array().is_some_and(|v| !v.is_empty()));
            previous_preparation = Some(p.id);
        }
        let mut raw = profile();
        raw.idml_space_policy = IdmlSpacePolicy::Preserve;
        raw.soft_hyphen_policy = SoftHyphenPolicy::Remove;
        let second = e.apply_mapping(stage, raw).unwrap().value;
        let raw = e.mapped_document(second).unwrap().value;
        assert_eq!(text(&raw.paragraphs[0]), "mot\u{2009};");
        assert_eq!(
            raw.events
                .iter()
                .filter(|v| v.reason == "removed-soft-hyphen")
                .count(),
            1
        );
        e.release_stage(StageRef::Editorial(stage)).unwrap();
        assert!(e.mapped_document(live).is_err());
        assert!(e.mapped_document(second).is_err());
        assert_eq!(e.editorial_stage_bytes(doc).unwrap().value.get(), 0);
        assert_eq!(e.source_bytes(doc).unwrap().value, fixture(case));
        assert_eq!(
            e.package_metadata(doc).unwrap().value.source_hash,
            source_hash
        );
        let over = e
            .build_editorial(
                doc,
                EditorialProfile {
                    include_mixed_layer_stories: true,
                    ..Default::default()
                },
            )
            .unwrap()
            .value;
        let ed = e.editorial_document(over).unwrap().value;
        assert!(
            ed.paragraphs
                .iter()
                .any(|p| p.runs.iter().any(|r| r.text == "mixed"))
        );
        assert_eq!(
            e.apply_mapping(over, profile()).unwrap_err().code(),
            "unmapped"
        );
    }
}
#[test]
fn retains_foreign_children_and_blocks_indeterminate_native_visibility() {
    let (mut e, d) = open("editorial-unknown");
    let ed = e.build_editorial(d, EditorialProfile::default()).unwrap();
    for code in ["unknown-condition-visibility", "unprojected-content"] {
        assert!(ed.diagnostics.iter().any(|d| d.code == code
            && matches!(d.severity, Severity::Error)
            && d.locator.is_some()));
    }
    let view = e.editorial_document(ed.value).unwrap().value;
    assert!(
        view.paragraphs
            .iter()
            .flat_map(|p| &p.runs)
            .any(|r| r.text == "retained")
    );
    assert!(e.apply_mapping(ed.value, profile()).is_err());
}
#[test]
fn projects_thin_space_inserted_by_indesign_without_modifying_its_idml() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/native/native-thin-space.idml"
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(bytes)),
        "e7d0cf5ab43674f3a1329445ad878a19ffd2e83aaab7b215607bb2cad0bfcc7f"
    );
    let mut e = Engine::new();
    let doc = e.open(bytes, vec![], limits()).unwrap().value;
    let source = e.source_part(doc, "Stories/Story_udf.xml").unwrap().value;
    assert_eq!(
        format!("{:x}", Sha256::digest(source)),
        "0a3ac833a0d09f2801cf9b93e0454922500e8cd5e29272ac2c31ff3d154a8830"
    );
    assert!(
        std::str::from_utf8(source)
            .unwrap()
            .contains("<Content>mot\u{2009};\u{ad}</Content>")
    );
    let ed = e
        .build_editorial(doc, EditorialProfile::default())
        .unwrap()
        .value;
    let mapped = e
        .apply_mapping(ed, MappingProfile::default())
        .unwrap()
        .value;
    let out = e.mapped_document(mapped).unwrap().value;
    assert_eq!(out.paragraphs.len(), 1);
    assert_eq!(text(&out.paragraphs[0]), "mot\u{202f};\u{ad}");
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].offsets[0].get(), 3);
    let p = e
        .prepare_pandoc(mapped, ProjectionTarget::default())
        .unwrap()
        .value;
    let projection = e.to_pandoc(p.id, vec![]).unwrap().value;
    assert_eq!(
        projection.ast["blocks"][0]["c"][0],
        json!({"t":"Str","c":"mot\u{202f};\u{ad}"})
    );
    assert_eq!(
        projection.receipt.source_hash,
        "e7d0cf5ab43674f3a1329445ad878a19ffd2e83aaab7b215607bb2cad0bfcc7f"
    );
    assert_eq!(e.source_bytes(doc).unwrap().value, bytes);
}

#[test]
fn projects_external_page_link_text_and_native_document_uri() {
    let (mut e, document) = open("external-page");
    let built = e
        .build_editorial(document, EditorialProfile::default())
        .unwrap();
    let mapped = e
        .apply_mapping(built.value, MappingProfile::default())
        .unwrap()
        .value;
    let prepared = e
        .prepare_pandoc(mapped, ProjectionTarget::default())
        .unwrap()
        .value;
    let projection = e.to_pandoc(prepared.id, vec![]).unwrap().value;
    assert_eq!(
        projection.ast["blocks"][0]["c"][0],
        json!({
            "t": "Link",
            "c": [["", [], []], [{"t": "Str", "c": "Chapter"}, {"t": "Space"}, {"t": "Str", "c": "Two"}],
                ["file:/source/Chapter%20Two.indd#id_DUK_42", ""]]
        })
    );
    assert_eq!(
        built
            .diagnostics
            .iter()
            .filter(|d| d.code == "external_page_not_portable")
            .count(),
        1
    );
}

#[test]
fn blocks_projection_for_a_selected_external_page_with_invalid_native_index() {
    let (mut e, document) = open("external-page-invalid-index");
    let built = e
        .build_editorial(document, EditorialProfile::default())
        .unwrap();
    let graph = &e
        .editorial_document(built.value)
        .unwrap()
        .value
        .resolved
        .reference_graph;
    let [edge] = graph.edges.as_slice() else {
        panic!("expected one hyperlink in the fixture");
    };
    let occurrence = graph.nodes[&edge.source].source.clone();
    assert_eq!(occurrence.native_id.as_deref(), Some("negative-index"));
    let mapped = e
        .apply_mapping(built.value, MappingProfile::default())
        .unwrap()
        .value;
    let prepared = e
        .prepare_pandoc(mapped, ProjectionTarget::default())
        .unwrap()
        .value;
    let error = e.to_pandoc(prepared.id, vec![]).unwrap_err();
    let diagnostic = error.diagnostic().unwrap();
    assert_eq!(diagnostic.code, "unresolved_pandoc_link");
    assert_eq!(diagnostic.part.as_deref(), Some(occurrence.part.as_str()));
    assert_eq!(diagnostic.locator, Some(occurrence.locator));
}

#[test]
fn retains_structures_and_rejects_dangling_deletions() {
    let (mut e, d) = open("editorial-relations");
    let id = e
        .build_editorial(d, EditorialProfile::default())
        .unwrap()
        .value;
    let ed = e.editorial_document(id).unwrap().value;
    assert_eq!(ed.media.len(), 1);
    assert!(matches!(&ed.media[0].origin,Some(MediaOrigin::Manifest(id)) if id.0=="picture"));
    assert!(ed.media[0].caption_node.is_some());
    assert!(ed.media[0].unavailable.is_none());
    assert_eq!(ed.resolved.tables[0].cells[0].span.1.get(), 2);
    assert!(
        ed.resolved
            .reference_graph
            .notes
            .iter()
            .any(|n| n.kind == NoteKind::Footnote)
    );
    assert!(ed.resolved.reference_graph.edges.iter().any(|edge|matches!(&edge.target,ReferenceTarget::External{href,..} if href=="https://example.test/a\u{2009}b")));
    assert_eq!(ed.paragraphs.iter().flat_map(|p| &p.math_fields).count(), 2);
    let mut mapper = profile();
    mapper
        .rules
        .iter_mut()
        .find(|r| r.source.name == "Code")
        .unwrap()
        .target = MappingTarget::RawInline {
        format: "html".into(),
        adapter_version: "1".into(),
    };
    let m = e.apply_mapping(id, mapper.clone()).unwrap().value;
    let result = e.mapped_document(m).unwrap().value;
    let all = result
        .paragraphs
        .iter()
        .map(text)
        .collect::<Vec<_>>()
        .join("|");
    for expected in [
        "foot\u{202f}one",
        "cell\u{202f}one",
        "caption\u{202f}one",
        "link\u{202f}label",
        "raw\u{2009}x",
        "after\u{2028}line\u{202f}\u{a0} \u{ad}",
    ] {
        assert!(all.contains(expected), "{expected:?} missing in {all:?}");
    }
    let mut deletion = mapper.clone();
    deletion
        .rules
        .iter_mut()
        .find(|r| r.source.name == "Code")
        .unwrap()
        .target = MappingTarget::Delete;
    let deleted = e.apply_mapping(id, deletion).unwrap().value;
    let result = e.mapped_document(deleted).unwrap().value;
    let fields = &e
        .editorial_document(id)
        .unwrap()
        .value
        .resolved
        .math_tools_fields;
    assert_eq!(
        fields
            .iter()
            .filter(|f| result.selected_placements.contains(&f.field_placement))
            .count(),
        1
    );
    assert!(result.paragraphs.iter().all(|p| !text(p).contains("raw")));
    assert!(
        result
            .events
            .iter()
            .any(|e| e.reason == "deleted-mapped-run")
    );
    assert!(
        result
            .selected_placements
            .contains(&e.editorial_document(id).unwrap().value.media[0].placement)
    );
    mapper
        .rules
        .iter_mut()
        .find(|r| r.source.name == "Opening")
        .unwrap()
        .target = MappingTarget::Delete;
    assert_eq!(
        e.apply_mapping(id, mapper).unwrap_err().code(),
        "deleted-reference-target"
    );
}

#[test]
fn validates_reusable_parameters_budget_and_stage_ownership() {
    let (mut e, doc) = open("editorial-selection");
    let err = e
        .resource_requirements(
            StageRef::Document(doc),
            OperationSpec::BuildEditorial {
                profile: EditorialProfile {
                    profile_version: 2,
                    ..Default::default()
                },
            },
        )
        .unwrap_err();
    assert_eq!(err.code(), "invalid_profile");
    let ed = e
        .build_editorial(doc, EditorialProfile::default())
        .unwrap()
        .value;
    let compound = e
        .editorial_document(ed)
        .unwrap()
        .value
        .resolved
        .workspace
        .compound;
    let sibling = e
        .build_sorted(compound, CompatibilityOptions::default())
        .unwrap()
        .value;
    for mutate in 0..6 {
        let mut p = profile();
        match mutate {
            0 => p.rules[0].target = MappingTarget::Header { level: 0 },
            1 => p.rules[0].target = MappingTarget::Emph,
            2 => p.roles = vec!["x".into(), "x".into()],
            3 => p.rules[0].roles.push("undeclared".into()),
            4 => {
                let mut rule = p.rules[0].clone();
                rule.target = MappingTarget::Plain;
                p.rules.push(rule);
            }
            _ => {
                p.rules[0].target = MappingTarget::RawBlock {
                    format: "".into(),
                    adapter_version: "1".into(),
                }
            }
        }
        assert_eq!(
            e.resource_requirements(
                StageRef::Editorial(ed),
                OperationSpec::ApplyMapping { profile: p.clone() }
            )
            .unwrap_err()
            .code(),
            "invalid_profile"
        );
        assert_eq!(
            e.apply_mapping(ed, p).unwrap_err().code(),
            "invalid_profile"
        );
    }
    let mut profile = profile();
    profile.roles.push("epigraph".into());
    profile.rules[0].roles.push("epigraph".into());
    let map = e.apply_mapping(ed, profile).unwrap().value;
    e.release_stage(StageRef::Editorial(ed)).unwrap();
    assert!(e.resolved_source(sibling).is_ok());
    assert!(e.mapped_document(map).is_err());
    assert!(e.editorial_stage_bytes(doc).unwrap().value.get() > 0);
    e.release_stage(StageRef::Sorted(sibling)).unwrap();
    assert!(e.compound_document(compound).is_err());
    assert_eq!(e.editorial_stage_bytes(doc).unwrap().value.get(), 0);

    // The source opens with a small derived-stage quota. A failed operation publishes no handles or charges.
    let mut l = limits();
    l.max_artifact_bytes = 8192.try_into().unwrap();
    let doc = e
        .open(&fixture("editorial-selection"), vec![], l)
        .unwrap()
        .value;
    assert_eq!(
        e.build_editorial(doc, EditorialProfile::default())
            .unwrap_err()
            .code(),
        "limit_exceeded"
    );
    assert_eq!(e.editorial_stage_bytes(doc).unwrap().value.get(), 0);
    assert!(e.source_bytes(doc).is_ok());
}

#[test]
fn keeps_repeated_math_fields_at_their_own_native_placement_after_the_break() {
    let bytes =
        include_bytes!("../../../../tests/fixtures/synthetic/math/repeated-after-break.idml");
    let mut e = Engine::new();
    let d = e.open(bytes, vec![], limits()).unwrap().value;
    let ed = e
        .build_editorial(
            d,
            EditorialProfile {
                include_off_workspace: true,
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let v = e.editorial_document(ed).unwrap().value;
    let fields = &v.resolved.math_tools_fields;
    assert_eq!(fields.len(), 2);
    assert_ne!(fields[0].owner_placement, fields[1].owner_placement);
    assert_ne!(fields[0].insertion_boundary, fields[1].insertion_boundary);
    assert_eq!(
        v.resolved.ordered_nodes[fields[0].field_placement.get() as usize].node,
        v.resolved.ordered_nodes[fields[1].field_placement.get() as usize].node
    );
    assert_eq!(
        v.paragraphs
            .iter()
            .map(|p| (
                p.runs.iter().map(|r| r.text.as_str()).collect::<String>(),
                p.math_fields.iter().map(|i| i.get()).collect::<Vec<_>>()
            ))
            .collect::<Vec<_>>(),
        [
            ("before".into(), vec![]),
            ("".into(), vec![0]),
            ("before".into(), vec![]),
            ("".into(), vec![1])
        ]
    );
}

#[test]
fn follows_technical_anchors_before_excluding_their_hidden_marker_text() {
    let (mut e, doc) = open("ordered-stories");
    let id = e
        .build_editorial(
            doc,
            EditorialProfile {
                include_mixed_layer_stories: true,
                ..Default::default()
            },
        )
        .unwrap()
        .value;
    let v = e.editorial_document(id).unwrap().value;
    assert!(
        v.resolved
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::StoryRef && r.target.is_some())
    );
    assert!(
        v.resolved
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::PaginationNote)
    );
    assert!(
        v.events.iter().any(|ev| ev.reason == "pagination-note"
            && ev.source.native_id.as_deref() == Some("pagination"))
    );
    assert!(v.events.iter().any(
        |ev| ev.reason == "hidden-layer" && ev.source.native_id.as_deref() == Some("anchored")
    ));
    // The figure itself is on a visible layer and was technically reached from an otherwise hidden marker.
    let compound = e
        .compound_document(v.resolved.workspace.compound)
        .unwrap()
        .value;
    let has = |native_id: &str| {
        v.selected_placements.iter().any(|at| {
            let node =
                &compound.nodes[v.resolved.ordered_nodes[at.get() as usize].node.get() as usize];
            e.xml_part(doc, &compound.parts[node.part.get() as usize])
                .unwrap()
                .value
                .nodes[node.source_node.get() as usize]
                .attribute(None, "Self")
                == Some(native_id)
        })
    };
    assert!(has("figure"));
    assert!(!has("anchored"));
}

#[test]
fn bounds_total_live_mappings_and_restores_capacity_after_release() {
    let mut e = Engine::new();
    let mut l = limits();
    l.max_artifact_bytes = 250_000.try_into().unwrap();
    let doc = e
        .open(&fixture("editorial-selection"), vec![], l)
        .unwrap()
        .value;
    let ed = e
        .build_editorial(doc, EditorialProfile::default())
        .unwrap()
        .value;
    let mut live = Vec::new();
    loop {
        let previous = e.editorial_stage_bytes(doc).unwrap().value;
        match e.apply_mapping(ed, profile()) {
            Ok(mapped) => {
                live.push(mapped.value);
                assert!(live.len() < 250);
            }
            Err(error) => {
                assert_eq!(error.code(), "limit_exceeded");
                assert_eq!(e.editorial_stage_bytes(doc).unwrap().value, previous);
                break;
            }
        }
    }
    let bytes = e.editorial_stage_bytes(doc).unwrap().value;
    e.release_stage(StageRef::Mapped(live.pop().unwrap()))
        .unwrap();
    let replay = e.apply_mapping(ed, profile()).unwrap().value;
    assert_eq!(e.editorial_stage_bytes(doc).unwrap().value, bytes);
    e.release(doc).unwrap();
    assert!(e.mapped_document(replay).is_err());
    assert!(e.editorial_document(ed).is_err());
}

fn review(case: &str) -> (Engine, DocumentId, EditorialId) {
    let (mut e, doc) = open(&format!("editorial-review-{case}"));
    let id = e
        .build_editorial(doc, EditorialProfile::default())
        .unwrap()
        .value;
    (e, doc, id)
}
fn delete_body() -> MappingProfile {
    let mut p = profile();
    p.rules
        .iter_mut()
        .find(|rule| rule.source.name == "Body")
        .unwrap()
        .target = MappingTarget::Delete;
    p
}
#[test]
fn checks_a_surviving_graphic_link_before_deleting_its_internal_anchor() {
    let (mut e, _, id) = review("pageitem");
    let view = e.editorial_document(id).unwrap().value;
    assert_eq!(view.media.len(), 1);
    assert!(
        view.resolved
            .reference_graph
            .edges
            .iter()
            .any(|e| e.usage == ReferenceUse::PageItem
                && matches!(e.target, ReferenceTarget::Internal { .. }))
    );
    assert_eq!(
        e.apply_mapping(id, delete_body()).unwrap_err().code(),
        "deleted-reference-target"
    );
    let (mut e, _, id) = review("both-ends");
    let map = e.apply_mapping(id, delete_body()).unwrap().value;
    let graphic = e.editorial_document(id).unwrap().value.media[0].placement;
    assert!(
        !e.mapped_document(map)
            .unwrap()
            .value
            .selected_placements
            .contains(&graphic)
    );
}
#[test]
fn deletes_only_the_mapped_logical_paragraph_inside_a_shared_source_range() {
    let (mut e, _, id) = review("logical-delete");
    let map = e.apply_mapping(id, delete_body()).unwrap().value;
    let mapped = e.mapped_document(map).unwrap().value;
    assert_eq!(
        mapped.paragraphs.iter().map(text).collect::<Vec<_>>(),
        ["keep"]
    );
    let p = &e.editorial_document(id).unwrap().value.paragraphs
        [mapped.paragraphs[0].paragraph.get() as usize];
    assert!(p.end_break);
    let r = &p.runs[mapped.paragraphs[0].runs[0].run.get() as usize];
    let range = r.range.unwrap();
    assert_eq!((range.start.get(), range.end.get()), (0, 4));
    assert!(mapped.selected_placements.contains(&r.placement));
}
#[test]
fn computes_named_fallback_and_drop_cap_on_retained_members() {
    let (mut e, _, id) = review("hidden-member");
    let view = e.editorial_document(id).unwrap().value;
    assert!(view.paragraphs[0].style.is_none());
    assert!(!view.used_styles.iter().any(|key| key.native_id == "pBody"));
    assert_eq!(view.paragraphs[1].runs[0].text, "Ca");
    assert!(
        view.paragraphs[1].runs[0]
            .styles
            .iter()
            .any(|k| k.native_id == "csNativeCap")
    );
    let mut p = profile();
    p.rules.retain(|r| r.source.name != "Body");
    let mapped = e.apply_mapping(id, p).unwrap().value;
    assert_eq!(
        text(&e.mapped_document(mapped).unwrap().value.paragraphs[0]),
        "neutral"
    );
}
#[test]
fn uses_the_relocated_figures_inherited_physical_layer() {
    let (e, _, id) = review("relocated-layer");
    let view = e.editorial_document(id).unwrap().value;
    assert!(
        view.resolved
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::FigureRef && r.target.is_some())
    );
    assert!(view.media.is_empty());
    assert!(view.events.iter().any(|ev| ev.reason == "hidden-layer"
        && ev.source.native_id.as_deref() == Some("shape")
        && ev.resources.get() == 1));
    let (mut e, _, id) = review("relocated-unknown");
    assert_eq!(
        e.apply_mapping(id, profile()).unwrap_err().code(),
        "unknown-layer-visibility"
    );
}
#[test]
fn projects_bare_xml_caption_with_variables_and_logical_breaks() {
    let (mut e, _, id) = review("caption");
    let view = e.editorial_document(id).unwrap().value;
    let caption = view.media[0].caption_node;
    assert!(caption.is_some());
    assert!(view.paragraphs.iter().all(|p| p.caption_node == caption));
    assert!(view.paragraphs[0].source_break.unwrap().range.is_none());
    let separator = view.paragraphs[1].source_break.unwrap().range.unwrap();
    assert_eq!((separator.start.get(), separator.end.get()), (4, 5));
    assert!(
        view.paragraphs
            .iter()
            .flat_map(|p| &p.runs)
            .any(|r| r.kind == RunKind::VariableResult && r.text == "saved\u{2009}folio")
    );
    let map = e
        .apply_mapping(id, MappingProfile::default())
        .unwrap()
        .value;
    assert_eq!(
        e.mapped_document(map)
            .unwrap()
            .value
            .paragraphs
            .iter()
            .map(text)
            .collect::<Vec<_>>(),
        ["one\u{202f}twosaved\u{202f}folio", "next", "last"]
    );
    let prep = e
        .prepare_pandoc(map, ProjectionTarget::default())
        .unwrap()
        .value;
    let final_doc = e.to_pandoc(prep.id, vec![]).unwrap().value;
    assert_eq!(final_doc.ast["blocks"].as_array().unwrap().len(), 1);
    let caption = &final_doc.ast["blocks"][0]["c"][1][1];
    assert_eq!(caption.as_array().unwrap().len(), 3);
    assert_eq!(caption[1]["c"][0]["c"], "next");
    assert_eq!(
        final_doc.receipt.paragraphs[1]
            .source_break
            .unwrap()
            .range
            .unwrap()
            .start
            .get(),
        4
    );
}
#[test]
fn resolves_escaped_drop_cap_and_ignores_native_null_style_bindings() {
    let (mut e, _, id) = review("bindings");
    let view = e.editorial_document(id).unwrap().value;
    assert_eq!(
        view.paragraphs[0].runs[0]
            .styles
            .iter()
            .map(|k| k.native_id.as_str())
            .collect::<Vec<_>>(),
        ["csNativeCap"]
    );
    assert!(
        !view
            .used_styles
            .iter()
            .any(|k| k.native_id.is_empty() || k.native_id == "n")
    );
    let map = e.apply_mapping(id, profile()).unwrap().value;
    assert_eq!(
        e.mapped_document(map)
            .unwrap()
            .value
            .paragraphs
            .iter()
            .map(text)
            .collect::<Vec<_>>(),
        ["ABC", "neutral"]
    );
}
#[test]
fn counts_graphical_properties_separately_from_structural_fields() {
    let (mut e, _, id) = review("graphics");
    let view = e.editorial_document(id).unwrap().value;
    assert_eq!(
        view.events
            .iter()
            .filter(|ev| ev.reason == "ignored-graphical-override")
            .count(),
        2
    );
    assert!(view.used_styles.is_empty());
    e.apply_mapping(id, MappingProfile::default()).unwrap();
}
#[test]
fn reserves_normalization_provenance_and_compound_work_before_construction() {
    let (mut probe, doc, ed) = review("quota");
    let basis = probe.editorial_stage_bytes(doc).unwrap().value.get();
    let raw = MappingProfile {
        idml_space_policy: IdmlSpacePolicy::Preserve,
        ..Default::default()
    };
    probe.apply_mapping(ed, raw.clone()).unwrap();
    let charge = probe.editorial_stage_bytes(doc).unwrap().value.get() - basis;
    let mut l = limits();
    l.max_artifact_bytes = (basis + charge * 16 + 32_000).try_into().unwrap();
    let mut e = Engine::new();
    let d = e
        .open(&fixture("editorial-review-quota"), vec![], l)
        .unwrap()
        .value;
    let ed = e
        .build_editorial(d, EditorialProfile::default())
        .unwrap()
        .value;
    for _ in 0..16 {
        e.apply_mapping(ed, raw.clone()).unwrap();
    }
    let before = e.editorial_stage_bytes(d).unwrap().value;
    let error = e.apply_mapping(ed, MappingProfile::default()).unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert!(
        error
            .diagnostic()
            .unwrap()
            .message
            .contains("normalization provenance"),
        "{error}"
    );
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, before);
    let normalization = error.diagnostic().unwrap().message.as_str();
    e.apply_mapping(ed, raw).unwrap();
    let after = e.editorial_stage_bytes(d).unwrap().value;
    let error = e
        .build_editorial(d, EditorialProfile::default())
        .unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert!(
        error.diagnostic().unwrap().message.contains("construction"),
        "{error}"
    );
    assert!(after > before);
    assert_eq!(e.editorial_stage_bytes(d).unwrap().value, after);
    eprintln!(
        "editorial={basis}, raw={charge}, limit={}, live16={}, normalization={normalization}, live17={}, nested={error}",
        basis + charge * 16 + 32_000,
        before.get(),
        after.get()
    );
}

#[test]
fn charges_each_source_identity_before_expanding_bare_paragraphs() {
    let (e, doc, id) = review("provenance-long");
    let view = e.editorial_document(id).unwrap().value;
    assert_eq!(view.paragraphs.len(), 120);
    let copies: usize = view
        .paragraphs
        .iter()
        .map(|p| p.source.part.len() + p.runs.iter().map(|r| r.source.part.len()).sum::<usize>())
        .sum();
    assert_eq!(copies, 120 * 2 * 1216);
    let mut limited = limits();
    limited.max_artifact_bytes = 175_000.try_into().unwrap();
    let mut small = Engine::new();
    let short = small
        .open(
            &fixture("editorial-review-provenance-short"),
            vec![],
            limited.clone(),
        )
        .unwrap()
        .value;
    let success = small
        .build_editorial(short, EditorialProfile::default())
        .unwrap()
        .value;
    assert_eq!(
        small
            .editorial_document(success)
            .unwrap()
            .value
            .paragraphs
            .len(),
        120
    );
    let long = small
        .open(
            &fixture("editorial-review-provenance-long"),
            vec![],
            limited,
        )
        .unwrap()
        .value;
    let error = small
        .build_editorial(long, EditorialProfile::default())
        .unwrap_err();
    eprintln!(
        "long source identity bytes={copies}, full live charge={}, limit=175000, error={error}",
        e.editorial_stage_bytes(doc).unwrap().value.get()
    );
    assert_eq!(error.code(), "limit_exceeded");
    assert!(
        error
            .diagnostic()
            .unwrap()
            .message
            .contains("source provenance construction"),
        "{error}"
    );
    assert_eq!(small.editorial_stage_bytes(long).unwrap().value.get(), 0);
}
#[test]
fn requires_visible_meaningful_content_from_a_style_donor() {
    let (mut e, _, id) = review("hidden-child");
    let view = e.editorial_document(id).unwrap().value;
    assert_eq!(view.paragraphs.len(), 2);
    assert!(view.paragraphs.iter().all(|p| p.style.is_none()));
    assert!(view.used_styles.is_empty(), "{:?}", view.used_styles);
    let mapped = e.apply_mapping(id, Default::default()).unwrap().value;
    assert_eq!(
        e.mapped_document(mapped)
            .unwrap()
            .value
            .paragraphs
            .iter()
            .map(text)
            .collect::<Vec<_>>(),
        ["neutral", "unstyled"]
    );
    let (mut e, _, id) = review("meaningful-donors");
    let view = e.editorial_document(id).unwrap().value;
    assert_eq!(view.paragraphs.len(), 3);
    assert!(
        view.paragraphs
            .iter()
            .all(|p| p.style.as_ref().is_some_and(|k| k.native_id == "pBody"))
    );
    assert!(
        view.paragraphs[0]
            .runs
            .iter()
            .any(|r| r.kind == RunKind::Object)
    );
    assert_eq!(view.paragraphs[1].math_fields.len(), 1);
    assert!(view.paragraphs[2].end_break);
    e.apply_mapping(id, profile()).unwrap();
}
#[test]
fn closes_deleted_reference_owners_over_all_selected_descendants() {
    let (mut e, _, id) = review("logical-delete");
    let mapped = e.apply_mapping(id, delete_body()).unwrap().value;
    let view = e.editorial_document(id).unwrap().value;
    let kept: std::collections::BTreeSet<_> = e
        .mapped_document(mapped)
        .unwrap()
        .value
        .selected_placements
        .iter()
        .copied()
        .collect();
    for &p in &kept {
        if let Some(parent) = view.resolved.ordered_nodes[p.get() as usize].parent
            && view.selected_placements.contains(&parent)
        {
            assert!(
                kept.contains(&parent),
                "retained {} under deleted {}",
                p.get(),
                parent.get()
            );
        }
    }
}
#[test]
fn keeps_a_hyperlink_live_while_its_math_field_survives() {
    for case in ["math-link", "math-link-bare"] {
        let (mut e, _, id) = review(case);
        let mut mapping = profile();
        mapping
            .rules
            .iter_mut()
            .find(|r| r.source.group_path == ["Works"])
            .unwrap()
            .target = MappingTarget::Delete;
        let mapped = e.apply_mapping(id, mapping.clone()).unwrap().value;
        let view = e.editorial_document(id).unwrap().value;
        let field = &view.resolved.math_tools_fields[0];
        let source = view
            .resolved
            .reference_graph
            .edges
            .iter()
            .find(|edge| edge.usage == ReferenceUse::Hyperlink)
            .unwrap()
            .source;
        let output = e.mapped_document(mapped).unwrap().value;
        if case == "math-link" {
            assert_eq!(output.paragraphs[0].math_fields.len(), 1);
        } else {
            assert!(output.paragraphs.iter().any(|p| text(p) == "outside"));
        }
        assert!(output.selected_placements.contains(&field.field_placement));
        assert!(
            output
                .selected_placements
                .iter()
                .any(|p| view.resolved.ordered_nodes[p.get() as usize].node == source)
        );
        mapping
            .rules
            .iter_mut()
            .find(|r| r.source.name == "Body")
            .unwrap()
            .target = MappingTarget::Delete;
        assert_eq!(
            e.apply_mapping(id, mapping).unwrap_err().code(),
            "deleted-reference-target"
        );
    }
}
#[test]
fn keeps_recorded_variables_literal_in_bare_and_styled_contexts() {
    let (mut e, _, id) = review("variable-literal");
    let view = e.editorial_document(id).unwrap().value;
    assert_eq!(view.paragraphs.len(), 2);
    assert!(
        view.paragraphs
            .iter()
            .any(|p| p.resolved_paragraph.is_some())
    );
    assert!(view.paragraphs.iter().any(|p| p.caption_node.is_some()));
    for p in &view.paragraphs {
        assert!(p.source_break.unwrap().range.is_none());
        assert_eq!(p.runs.len(), 2);
        for (r, v) in p.runs.iter().zip(["a\tb\u{2029}c\u{2009}x", ""]) {
            assert_eq!((r.kind, r.text.as_str()), (RunKind::VariableResult, v));
            let range = r.range.unwrap();
            assert_eq!(
                (range.start.get(), range.end.get()),
                (0, v.chars().count() as u64)
            );
        }
    }
    let mapped = e.apply_mapping(id, Default::default()).unwrap().value;
    for p in &e.mapped_document(mapped).unwrap().value.paragraphs {
        assert_eq!(text(p), "a\tb\u{2029}c\u{202f}x");
    }
    let prep = e
        .prepare_pandoc(mapped, ProjectionTarget::default())
        .unwrap()
        .value;
    let projected = e.to_pandoc(prep.id, vec![]).unwrap().value;
    assert!(
        projected
            .ast
            .to_string()
            .contains(&serde_json::to_string("a\tb\u{2029}c\u{202f}x").unwrap())
    );
    assert!(
        projected
            .receipt
            .paragraphs
            .iter()
            .all(|p| p.runs.iter().all(|r| r.kind == RunKind::VariableResult))
    );
}

#[test]
fn scoped_policy_only_relaxes_the_hyperlink_deletion_guard() {
    let (mut e, _, ed) = review("pageitem");
    let mapped = e
        .apply_mapping_with(
            ed,
            MappingRequest {
                profile: delete_body(),
                references: ReferencePolicy::KeepText,
            },
        )
        .unwrap()
        .value;
    let prep = e.prepare_pandoc(mapped, Default::default()).unwrap().value;
    let output = e.to_pandoc(prep.id, vec![]).unwrap();
    assert_eq!(
        output
            .diagnostics
            .iter()
            .filter(|d| d.code == "link-removed-mapping-removed-target")
            .count(),
        1
    );

    let (mut e, _, ed) = review("relocated-unknown");
    assert_eq!(
        e.apply_mapping_with(
            ed,
            MappingRequest {
                profile: profile(),
                references: ReferencePolicy::KeepText
            }
        )
        .unwrap_err()
        .code(),
        "unknown-layer-visibility"
    );
}
