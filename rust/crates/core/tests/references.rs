mod support;
use idmlflow_core::*;
use serde_json::Value;

fn opened(bytes: &[u8], artifact: u64) -> (Engine, DocumentId, CompoundId, CompatibilityOptions) {
    let mut e = Engine::new();
    let mut limits = support::test_limits();
    limits.max_package_bytes = 2_000_000.try_into().unwrap();
    limits.max_expanded_bytes = 8_000_000.try_into().unwrap();
    limits.max_part_bytes = 4_000_000.try_into().unwrap();
    limits.max_entries = 500.try_into().unwrap();
    limits.max_xml_depth = 128.try_into().unwrap();
    limits.max_xml_nodes = 200_000.try_into().unwrap();
    limits.max_xml_text_bytes = 4_000_000.try_into().unwrap();
    limits.max_artifact_bytes = artifact.try_into().unwrap();
    let d = e
        .open(bytes, support::manifest("references"), limits)
        .unwrap()
        .value;
    let mut opts = CompatibilityOptions::default();
    opts.overrides
        .insert("output-items-not-on-workspace".into(), true.into());
    let c = e.build_compound(d, opts.clone()).unwrap().value;
    (e, d, c, opts)
}

#[test]
fn keeps_multiblock_notes_and_resolves_cross_references() {
    let (mut engine, _, compound, opts) = opened(&support::fixture("references"), 8_000_000);
    let sorted = engine.build_sorted(compound, opts).unwrap().value;
    let source = serde_json::to_value(engine.resolved_source(sorted).unwrap().value).unwrap();
    let graph = &source["referenceGraph"];
    assert!(graph.is_object(), "missing native reference graph");
    assert_eq!(graph["notes"][0]["blocks"].as_array().unwrap().len(), 2);
    assert!(
        graph["edges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["target"]["kind"] != Value::String("unresolved".into()))
    );
}

fn native(g: &ReferenceGraph, n: SafeInteger) -> Option<&str> {
    g.nodes[&n].source.native_id.as_deref()
}
fn target(g: &ReferenceGraph, e: &ReferenceEdge) -> Option<String> {
    if let ReferenceTarget::Internal { node } = e.target {
        native(g, node).map(str::to_owned)
    } else {
        None
    }
}
fn case(name: &str) -> (Engine, SortedId, TaggedId, CompatibilityOptions) {
    let (mut e, _, c, opts) = opened(&support::fixture(name), 8_000_000);
    let s = e.build_sorted(c, opts.clone()).unwrap().value;
    let t = e.to_tagged(s, opts.clone()).unwrap().value;
    (e, s, t, opts)
}

fn hyperlink<'a>(g: &'a ReferenceGraph, source: &str) -> &'a ReferenceEdge {
    g.edges
        .iter()
        .find(|e| e.usage == ReferenceUse::Hyperlink && native(g, e.source) == Some(source))
        .expect("native hyperlink source")
}

#[test]
fn resolves_bare_external_page_and_preserves_its_native_identity_in_hub() {
    let (mut e, document, compound, opts) = opened(&support::fixture("external-page"), 8_000_000);
    let resolved = e.build_sorted(compound, opts.clone()).unwrap();
    let tagged = e.to_tagged(resolved.value, opts.clone()).unwrap().value;
    let sorted = e.resolved_source(resolved.value).unwrap().value;
    let graph = &sorted.reference_graph;
    let edge = hyperlink(graph, "page");
    assert_eq!(native(graph, edge.owner.unwrap()), Some("page-link"));
    let ReferenceTarget::External {
        href,
        destination: Some(destination),
    } = &edge.target
    else {
        panic!(
            "expected an external page destination, got {:?}",
            edge.target
        );
    };
    let native_destination = &graph.nodes[destination];
    assert_eq!(&native_destination.kind, "HyperlinkExternalPageDestination");
    assert_eq!(native(graph, *destination), Some("u1234"));
    let physical = e
        .xml_part(document, "designmap.xml")
        .unwrap()
        .value
        .nodes
        .iter()
        .find(|node| node.attribute(None, "Self") == Some("u1234"))
        .unwrap();
    assert_eq!(physical.attribute(None, "DestinationPageIndex"), Some("0"));
    assert_eq!(
        native_destination.source,
        physical.source_ref("designmap.xml")
    );
    assert_eq!(href, "file:/source/Chapter%20Two.indd#id_DUK_42");
    assert!(graph.unresolved().is_empty());

    for diagnostics in [resolved.diagnostics, validate_references(graph)] {
        let warnings: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.code == "external_page_not_portable")
            .collect();
        let [warning] = warnings.as_slice() else {
            panic!("expected one portability warning, got {diagnostics:?}");
        };
        assert!(matches!(warning.severity, Severity::Warning));
        assert_eq!(warning.part.as_deref(), Some("designmap.xml"));
        assert_eq!(warning.locator, Some(physical.locator));
        assert!(
            warning
                .message
                .contains("does not provide portable navigation")
        );
    }

    let hub = e.project_hub_properties(tagged, &opts).unwrap().value;
    let emitted = hub
        .references
        .elements
        .iter()
        .find(|link| link.use_source == edge.source)
        .unwrap();
    assert_eq!(emitted.href.as_deref(), Some(href.as_str()));
    assert!(emitted.linkend.is_none());
    let label: String = emitted
        .content_runs
        .iter()
        .map(|r| {
            sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize]
                .text
                .as_str()
        })
        .collect();
    assert_eq!(label, "Chapter Two");
}

#[test]
fn preserves_bare_and_qualified_destination_kinds_and_lexical_paths() {
    let (e, s, _, _) = case("external-page-controls");
    let graph = &e.resolved_source(s).unwrap().value.reference_graph;
    for (source, id, expected_href) in [
        ("bare-url", "uurl", "https://example.test/bare"),
        (
            "qualified-url",
            "HyperlinkURLDestination/site",
            "https://example.test/qualified",
        ),
        (
            "relative-page",
            "urelative",
            "file:Subfolder/Chapter%20Three.indd#id_DUK_46",
        ),
        (
            "windows-page",
            "HyperlinkExternalPageDestination/windows",
            "file:/C:/Books/Chapter%20Four.indd#id_DUK_47",
        ),
        (
            "unc-page",
            "uunc",
            "file://files/library/Chapter%20Five.indd#id_DUK_48",
        ),
        (
            "forward-slash-drive",
            "udrive",
            "file:/C:/source/Chapter%20Two.indd#id_DUK_49",
        ),
    ] {
        let edge = hyperlink(graph, source);
        assert!(
            matches!(&edge.target,
            ReferenceTarget::External { href, destination: Some(node) }
                if href == expected_href && native(graph, *node) == Some(id)),
            "{source}: {:?}",
            edge.target
        );
    }
    assert_eq!(
        target(graph, hyperlink(graph, "bare-text")).as_deref(),
        Some("utext")
    );
    assert!(graph.unresolved().is_empty());
    assert_eq!(
        validate_references(graph)
            .iter()
            .filter(|d| d.code == "external_page_not_portable")
            .count(),
        4
    );
}

#[test]
fn rejects_external_pages_without_concordant_native_identity_and_usable_metadata() {
    let (e, s, _, _) = case("external-page-errors");
    let graph = &e.resolved_source(s).unwrap().value.reference_graph;
    let diagnostics = validate_references(graph);
    for (source, code) in [
        ("key-conflict", "wrong_destination"),
        ("duplicate-self", "ambiguous_target"),
        ("duplicate-key", "ambiguous_target"),
        ("missing-target", "missing_target"),
        ("wrong-kind", "wrong_destination"),
        ("missing-key", "missing_target"),
        ("negative-index", "invalid_page_index"),
        ("missing-index", "missing_page_index"),
        ("fractional-index", "invalid_page_index"),
        ("unsafe-index", "invalid_page_index"),
        ("nondecimal-index", "invalid_page_index"),
        ("missing-path", "missing_external_file"),
        ("blank-path", "missing_external_file"),
        ("uri-path", "invalid_external_file"),
        ("control-path", "invalid_external_file"),
        ("one-letter-uri-path", "invalid_external_file"),
    ] {
        let edge = hyperlink(graph, source);
        assert!(
            matches!(&edge.target, ReferenceTarget::Unresolved { reason } if *reason == code),
            "{source}: {:?}",
            edge.target
        );
        let occurrence = &graph.nodes[&edge.source].source;
        assert!(
            diagnostics.iter().any(|d| {
                d.code == code
                    && d.part.as_deref() == Some(occurrence.part.as_str())
                    && d.locator == Some(occurrence.locator)
            }),
            "missing localized diagnostic for {source}"
        );
    }
    assert!(
        diagnostics
            .iter()
            .all(|d| d.code != "external_page_not_portable")
    );
}

#[test]
fn keeps_distinct_call_edges_backlinks_orphans_and_index_provenance() {
    let (e, s, t, opts) = case("references");
    let sorted = e.resolved_source(s).unwrap().value;
    let g = &sorted.reference_graph;
    assert!(g.unresolved().is_empty());
    let calls: Vec<_> = g
        .edges
        .iter()
        .filter(|e| e.usage == ReferenceUse::EndnoteCall)
        .map(|e| (native(g, e.source), target(g, e), e.per_story_number))
        .collect();
    assert_eq!(
        calls,
        [
            (Some("callA"), Some("body".into()), Some(9)),
            (Some("callB"), Some("body".into()), Some(10))
        ]
    );
    let backlink = g
        .edges
        .iter()
        .find(|e| e.usage == ReferenceUse::EndnoteBacklink)
        .unwrap();
    assert_eq!(target(g, backlink).as_deref(), Some("callA"));
    let note = g
        .notes
        .iter()
        .find(|n| native(g, n.node) == Some("body"))
        .unwrap();
    assert_eq!(note.blocks.len(), 2);
    assert!(
        g.notes
            .iter()
            .any(|n| native(g, n.node) == Some("orphan") && n.blocks.len() == 1)
    );
    assert_eq!(
        g.notes
            .iter()
            .find(|n| n.kind == NoteKind::Revision)
            .unwrap()
            .author
            .as_deref(),
        Some("Ada")
    );
    assert!(
        g.edges
            .iter()
            .any(|e| e.usage == ReferenceUse::SeeAlso
                && target(g, e).as_deref() == Some("TopicnArt"))
    );
    assert!(
        g.edges.iter().any(|e| e.usage == ReferenceUse::See
            && target(g, e).as_deref() == Some("TopicnArtTopicnInk"))
    );
    let hub = e.project_hub_properties(t, &opts).unwrap().value;
    assert_eq!(
        hub.references
            .elements
            .iter()
            .filter(|e| e.remap == Some("EndnoteRange"))
            .map(|e| e.number)
            .collect::<Vec<_>>(),
        [Some(1), Some(2)]
    );
    let placed = hub
        .references
        .index_terms
        .iter()
        .find(|x| x.placement.is_some())
        .unwrap();
    assert_eq!(
        placed
            .levels
            .iter()
            .map(|n| native(g, *n))
            .collect::<Vec<_>>(),
        [Some("TopicnArt"), Some("TopicnArtTopicnInk")]
    );
    let page = sorted
        .relations
        .iter()
        .find(|r| r.kind == RelationKind::PageReference)
        .unwrap()
        .target;
    assert_eq!(placed.source_page, page);
    assert!(page.is_some());
    assert!(
        hub.references
            .elements
            .iter()
            .any(|e| e.href.as_deref() == Some("file:/C:/A%20B/autre.indd#id_DUK_22"))
    );
}
#[test]
fn distinguishes_invalid_destinations_and_keeps_native_text() {
    let (e, s, t, opts) = case("reference-errors");
    let sorted = e.resolved_source(s).unwrap().value;
    let g = &sorted.reference_graph;
    let reasons: Vec<_> = g
        .unresolved()
        .iter()
        .filter_map(|e| {
            if let ReferenceTarget::Unresolved { reason } = e.target {
                Some(reason)
            } else {
                None
            }
        })
        .collect();
    assert!(
        reasons.contains(&"clipboard_scrap")
            && reasons.contains(&"missing_target")
            && reasons.contains(&"wrong_endnote_backlink"),
        "{reasons:?}"
    );
    let output = e.project_hub_properties(t, &opts).unwrap().value;
    assert!(
        output
            .references
            .elements
            .iter()
            .any(|e| e.remap == Some("InDesignClipboardScrap") && e.href.as_deref() == Some(""))
    );
    let text = sorted
        .paragraphs
        .iter()
        .flat_map(|p| &p.runs)
        .map(|r| r.text.as_str())
        .collect::<String>();
    for word in ["before", "between", "after", "other work", "title"] {
        assert!(text.contains(word), "{word}");
    }
    assert!(!validate_references(g).is_empty());
    let (e, s, _, _) = case("reference-duplicates");
    assert!(
        validate_references(&e.resolved_source(s).unwrap().value.reference_graph)
            .iter()
            .any(|d| d.code == "ambiguous_target")
    );
    let (e, s, _, _) = case("reference-cycle");
    assert!(
        validate_references(&e.resolved_source(s).unwrap().value.reference_graph)
            .iter()
            .any(|d| d.code == "index_reference_cycle")
    );
}
#[test]
fn story_restart_keeps_source_start_and_marker_text() {
    let (e, _, t, opts) = case("reference-restart");
    let out = e.project_hub_properties(t, &opts).unwrap().value;
    assert_eq!(
        out.references
            .elements
            .iter()
            .filter(|e| e.remap == Some("EndnoteRange"))
            .map(|e| e.number)
            .collect::<Vec<_>>(),
        [Some(9), Some(10)]
    );
    assert_eq!(
        out.references
            .elements
            .iter()
            .find(|e| e.remap == Some("EndnoteMarker"))
            .unwrap()
            .number,
        Some(9)
    );
}
#[test]
fn rejects_reference_amplification_without_consuming_source() {
    let (bytes, limit) = (support::fixture("reference-amplification"), 750_000);
    let (mut e, d, c, opts) = opened(&bytes, limit);
    assert_eq!(
        e.build_sorted(c, opts).unwrap_err().code(),
        "limit_exceeded"
    );
    assert!(!e.compound_document(c).unwrap().value.nodes.is_empty());
    assert!(e.package_metadata(d).is_ok());
}

#[test]
fn selects_page_item_link_first_free_page_and_note_only_superscript() {
    let (e, s, t, opts) = case("reference-details");
    let sorted = e.resolved_source(s).unwrap().value;
    let g = &sorted.reference_graph;
    let hub = e.project_hub_properties(t, &opts).unwrap().value;
    let term = hub
        .references
        .index_terms
        .iter()
        .find(|t| t.placement.is_some())
        .unwrap();
    assert_eq!(native(g, term.source_page.unwrap()), Some("pg1"));
    assert_eq!(term.page_number_role, Some("hub:pagenum-bold"));
    assert!(
        hub.references
            .elements
            .iter()
            .any(|e| native(g, e.source_node) == Some("frame")
                && e.linkend.as_deref() == Some("id_page_12"))
    );
    let page_ids: Vec<_> = hub
        .references
        .elements
        .iter()
        .filter_map(|e| e.id.as_deref())
        .filter(|id| id.starts_with("page_"))
        .collect();
    assert_eq!(page_ids, ["page_12", "page_12_2"]);
    let json = serde_json::to_value(hub.references).unwrap();
    assert_eq!(
        json["noteOnlySuperscripts"].as_array().map(Vec::len),
        Some(1),
        "note-only superscript needs a phrase wrapper"
    );
}
#[test]
fn prefers_sorted_duplicate_topic_and_rejects_generated_collisions_and_depth() {
    let (e, s, _, _) = case("reference-index-selection");
    let g = &e.resolved_source(s).unwrap().value.reference_graph;
    for e in g
        .edges
        .iter()
        .filter(|e| matches!(e.usage, ReferenceUse::See | ReferenceUse::IndexPlacement))
    {
        let ReferenceTarget::Internal { node } = e.target else {
            panic!("missing selected topic")
        };
        assert_eq!(
            g.topics.iter().find(|t| t.node == node).unwrap().name,
            "Ink"
        );
    }
    for (case_name, code) in [
        ("reference-collision", "duplicate_reference_id"),
        ("reference-deep-index", "index_depth"),
    ] {
        let (e, s, t, opts) = case(case_name);
        assert_eq!(e.project_hub_properties(t, &opts).unwrap_err().code(), code);
        assert!(e.tagged_document(t).is_ok() && e.resolved_source(s).is_ok());
    }
}

#[test]
fn validates_current_graph_edges_and_reopens_to_the_same_identities() {
    let (e, s, _, _) = case("references");
    let g = &e.resolved_source(s).unwrap().value.reference_graph;
    let (e2, s2, _, _) = case("references");
    let g2 = &e2.resolved_source(s2).unwrap().value.reference_graph;
    assert_eq!(
        g.nodes
            .values()
            .map(|n| (&n.source, &n.identity))
            .collect::<Vec<_>>(),
        g2.nodes
            .values()
            .map(|n| (&n.source, &n.identity))
            .collect::<Vec<_>>()
    );
    let mut graph = ReferenceGraph::default();
    let call = g
        .edges
        .iter()
        .find(|e| e.usage == ReferenceUse::EndnoteCall)
        .unwrap();
    let n = &g.nodes[&call.source];
    graph.nodes.insert(
        call.source,
        ReferenceNode {
            source: n.source.clone(),
            identity: n.identity.clone(),
            kind: n.kind.clone(),
        },
    );
    graph.edges.push(ReferenceEdge {
        source: call.source,
        owner: None,
        usage: ReferenceUse::EndnoteCall,
        target: ReferenceTarget::Internal { node: call.source },
        per_story_number: None,
    });
    assert!(
        validate_references(&graph)
            .iter()
            .any(|d| d.code == "wrong_target_kind")
    );
    graph.edges[0].target = ReferenceTarget::Internal {
        node: 1_000_000.try_into().unwrap(),
    };
    assert!(
        validate_references(&graph)
            .iter()
            .any(|d| d.code == "missing_target")
    );
}

#[test]
fn groups_orphan_index_signatures_and_splits_distinct_see_destinations() {
    let (e, s, t, opts) = case("reference-index-groups");
    let g = &e.resolved_source(s).unwrap().value.reference_graph;
    let hub = e.project_hub_properties(t, &opts).unwrap().value;
    let color: Vec<_> = hub
        .references
        .index_terms
        .iter()
        .filter(|term| native(g, *term.levels.last().unwrap()) == Some("TopicnColor"))
        .collect();
    assert_eq!(
        color.len(),
        2,
        "each distinct see needs its own compatibility indexterm"
    );
    assert_ne!(color[0].id, color[1].id);
    for term in color {
        assert_eq!(
            term.cross_references
                .iter()
                .map(|r| r.usage)
                .collect::<Vec<_>>(),
            [ReferenceUse::SeeAlso, ReferenceUse::See]
        );
    }
    assert_eq!(
        hub.references
            .index_terms
            .iter()
            .filter(|term| matches!(
                native(g, *term.levels.last().unwrap()),
                Some("TopicnOther" | "TopicnOtherCopy")
            ))
            .count(),
        1
    );
}

#[test]
fn keeps_the_text_fragments_of_a_split_external_link() {
    let (e, s, t, opts) = case("reference-split-link");
    let sorted = e.resolved_source(s).unwrap().value;
    let hub = e.project_hub_properties(t, &opts).unwrap().value;
    let link = hub
        .references
        .elements
        .iter()
        .find(|e| e.role == Some("same-work-external"))
        .unwrap();
    let data = serde_json::to_value(link).unwrap();
    let runs = data["contentRuns"]
        .as_array()
        .expect("split link needs its run provenance");
    let fragments: Vec<_> = runs
        .iter()
        .map(|rr| {
            sorted.paragraphs[rr["paragraph"].as_u64().unwrap() as usize].runs
                [rr["run"].as_u64().unwrap() as usize]
                .text
                .as_str()
        })
        .collect();
    assert_eq!(fragments, ["other", "work"]);
    assert_ne!(runs[0]["paragraph"], runs[1]["paragraph"]);
}

fn review() -> (ReferenceView, Value) {
    let (e, s, t, o) = case("reference-review");
    let sorted = e.resolved_source(s).unwrap().value;
    let g = &sorted.reference_graph;
    let names = g
        .nodes
        .iter()
        .filter_map(|(id, n)| Some((id.get(), n.source.native_id.clone()?)))
        .collect();
    let hub =
        serde_json::to_value(e.project_hub_properties(t, &o).unwrap().value.references).unwrap();
    (ReferenceView { names }, hub)
}
struct ReferenceView {
    names: std::collections::BTreeMap<u64, String>,
}
impl ReferenceView {
    fn name(&self, v: &Value) -> Option<&str> {
        self.names.get(&v.as_u64()?).map(String::as_str)
    }
}
#[test]
fn review_preserves_unresolved_seealso_label() {
    let (e, s, _, _) = case("reference-review");
    let diagnostics = validate_references(&e.resolved_source(s).unwrap().value.reference_graph);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == "missing_topic" && d.locator.is_some())
    );
    let (_, h) = review();
    let uses: Vec<_> = h["indexTerms"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["crossReferences"].as_array().unwrap())
        .collect();
    let missing = uses
        .iter()
        .find(|e| e["text"] == "Absent, Blue")
        .expect("missing visible seealso");
    assert!(missing["linkend"].is_null() && missing["targetTopic"].is_null());
}
#[test]
fn review_groups_before_attaching_cross_references() {
    let (g, h) = review();
    let terms = h["indexTerms"].as_array().unwrap();
    let winner = terms
        .iter()
        .find(|t| g.name(&t["sourceNode"]) == Some("a"))
        .unwrap();
    assert!(
        winner["crossReferences"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["text"] == "Target"),
        "cross-reference belongs to placement a"
    );
    assert!(
        !terms
            .iter()
            .any(|t| g.name(&t["sourceNode"]) == Some("TopicnInk"))
    );
}
#[test]
fn review_keeps_marker_numbers_and_legacy_hidden_owners() {
    let (g, h) = review();
    let terms = h["indexTerms"].as_array().unwrap();
    for (id, num) in [("z", "12"), ("a", "12"), ("b", "19"), ("t", "19")] {
        let t = terms
            .iter()
            .find(|t| g.name(&t["sourceNode"]) == Some(id))
            .unwrap();
        assert_eq!(t["pageNumber"], num, "marker for {id}");
        assert!(t["sourcePage"].is_null());
    }
    assert!(
        h["elements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "pageend_12" && g.name(&e["sourceNode"]) == Some("marker"))
    );
}
#[test]
fn review_unselected_placement_leaves_header_term() {
    let (g, h) = review();
    assert!(
        h["indexTerms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| g.name(&t["sourceNode"]) == Some("TopicnHidden") && t["placement"].is_null())
    );
}
#[test]
fn review_inline_shapes_and_table_break_keep_note_scope() {
    let (mut e, d, c, o) = opened(&support::fixture("reference-review"), 8_000_000);
    let s = e.build_sorted(c, o).unwrap().value;
    let g = &e.resolved_source(s).unwrap().value.reference_graph;
    let note = g
        .notes
        .iter()
        .find(|n| n.kind == NoteKind::Footnote)
        .unwrap();
    let compound = e.compound_document(c).unwrap().value;
    let ids: Vec<Vec<_>> = note
        .blocks
        .iter()
        .map(|block| {
            block
                .content
                .iter()
                .map(|content| {
                    assert!(content.range.is_none());
                    let physical = &compound.nodes[content.node.get() as usize];
                    let arena = e
                        .xml_part(d, &compound.parts[physical.part.get() as usize])
                        .unwrap()
                        .value;
                    arena.nodes[physical.source_node.get() as usize]
                        .attribute(None, "Self")
                        .unwrap()
                })
                .collect()
        })
        .collect();
    assert_eq!(ids, [vec!["art-oval", "nested-table"], vec!["art-polygon"]]);
}

#[test]
fn review_records_note_anchor_receiver_and_page_object_use() {
    let (e, _, t, o) = case("reference-details");
    let hub =
        serde_json::to_value(e.project_hub_properties(t, &o).unwrap().value.references).unwrap();
    let body = hub["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "id_en-body")
        .unwrap();
    assert!(
        body["attachment"]["parent"].is_number(),
        "missing concrete tagged receiver"
    );
    let item = hub["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["remap"] == "HyperlinkPageDestination")
        .unwrap();
    assert!(item["useSource"].is_number() && item["useSource"] != item["sourceNode"]);
}
#[test]
fn review_bounds_shared_page_number_font_scan() {
    let bytes = support::fixture("reference-style-budget");
    for (limit, ok) in [(1_000_000, false), (3_500_000, true)] {
        let (mut e, d, c, o) = opened(&bytes, limit);
        let s = e.build_sorted(c, o.clone()).unwrap().value;
        let t = e.to_tagged(s, o.clone()).unwrap().value;
        let out = e.project_hub_properties(t, &o);
        if ok {
            assert_eq!(
                out.unwrap()
                    .value
                    .references
                    .index_terms
                    .iter()
                    .filter(|t| t.page_number_role == Some("hub:pagenum-bold"))
                    .count(),
                130
            );
        } else {
            assert_eq!(
                out.expect_err("an over-budget first scan must fail").code(),
                "limit_exceeded"
            );
            assert!(
                e.tagged_document(t).is_ok()
                    && e.resolved_source(s).is_ok()
                    && e.package_metadata(d).is_ok()
            );
        }
    }
}

#[test]
fn review_uses_the_first_extracted_item_for_group_pagination() {
    let (e, s, t, o) = case("reference-pagination-groups");
    let graph = &e.resolved_source(s).unwrap().value.reference_graph;
    let entries = e
        .project_hub_properties(t, &o)
        .unwrap()
        .value
        .references
        .index_terms;
    for (id, page, origin) in [
        ("TopicnUnplaced", "55", "end"),
        ("a", "55", "end"),
        ("b", "12", "pg1"),
    ] {
        let term = entries
            .iter()
            .find(|t| native(graph, t.source_node) == Some(id))
            .unwrap();
        assert_eq!(
            term.page_number.as_deref(),
            Some(page),
            "group containing {id}"
        );
        assert_eq!(
            native(graph, term.page_number_source.unwrap()),
            Some(origin)
        );
    }
}

#[test]
fn review_range_without_separator_anchors_before_its_explicit_paragraph() {
    let (e, _, t, o) = case("reference-note-receivers");
    let tagged = &e.tagged_document(t).unwrap().value.nodes;
    let entries = e.project_hub_properties(t, &o).unwrap().value.references;
    let attachment = entries
        .elements
        .iter()
        .find(|e| e.id.as_deref() == Some("id_en-orphan"))
        .unwrap()
        .attachment
        .unwrap();
    let next = &tagged[attachment.before.unwrap().get() as usize];
    assert_eq!(
        next.name.as_ref().map(|q| q.local.as_str()),
        Some("genPara")
    );
    assert_eq!(next.parent, Some(attachment.parent));
}

#[test]
fn distinguishes_index_boundaries_from_first_projected_hidden_condition() {
    let (e, s, t, o) = case("reference-marker-conditions");
    let graph = &e.resolved_source(s).unwrap().value.reference_graph;
    let h = e.project_hub_properties(t, &o).unwrap().value;
    for (owner, page) in [("long", "41"), ("mixed", "42"), ("regular", "43")] {
        let m = graph
            .page_markers
            .iter()
            .find(|m| native(graph, m.owner) == Some(owner))
            .unwrap();
        assert!(m.end);
        assert_eq!(m.number, page);
        let term = h
            .references
            .index_terms
            .iter()
            .find(|t| native(graph, t.source_node) == Some(&format!("{owner}-ref")))
            .unwrap();
        assert_eq!(term.page_number_source, Some(m.owner));
        assert_eq!(term.page_number.as_deref(), Some(page));
    }
    let own = graph
        .page_markers
        .iter()
        .find(|m| native(graph, m.owner) == Some("same"))
        .expect(
            "index accepts an AppliedConditions attribute in any namespace on HiddenText itself",
        );
    assert!(own.end && own.owner == own.source);
    let anchors: Vec<_> = h
        .references
        .elements
        .iter()
        .filter_map(|e| {
            let name = native(graph, e.source_node)?;
            matches!(name, "long" | "mixed" | "regular" | "own-first")
                .then_some((name, e.id.as_deref()))
        })
        .collect();
    assert_eq!(
        anchors,
        [
            ("own-first", Some("page_99")),
            ("mixed", Some("page_42")),
            ("regular", Some("pageend_43_3"))
        ]
    );
}

#[test]
fn preserves_embedded_range_name_attributes_child_and_adjacent_empty_paragraph() {
    let (e, s, t, _) = case("reference-embedded-range");
    let nodes = &e.tagged_document(t).unwrap().value.nodes;
    let range = nodes
        .iter()
        .position(|n| {
            n.origin == TagOrigin::Embedded
                && n.name.as_ref().is_some_and(|q| q.local == "EndnoteRange")
        })
        .expect("embedded EndnoteRange wrapper");
    assert_eq!(nodes[range].attributes["reader"], "editor");
    let sorted = e.resolved_source(s).unwrap().value;
    let child = nodes
        .iter()
        .position(|n| {
            n.run.is_some_and(|r| {
                sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize].text
                    == "preserved child"
            })
        })
        .unwrap();
    let mut ancestor = nodes[child].parent;
    while let Some(i) = ancestor {
        if i.get() as usize == range {
            break;
        }
        ancestor = nodes[i.get() as usize].parent;
    }
    assert!(ancestor.is_some(), "text must remain within its user tag");
    let next = (range + 1..nodes.len())
        .find(|&i| nodes[i].parent == nodes[range].parent)
        .expect("neighbor");
    assert_eq!(nodes[next].name.as_ref().unwrap().local, "genPara");
    assert!(
        !nodes
            .iter()
            .any(|n| n.parent.is_some_and(|p| p.get() as usize == next)),
        "adjacent empty paragraph"
    );
}

#[test]
fn review_validates_reference_source_and_owner_kinds() {
    let (e, s, _, _) = case("references");
    let mut graph = e.resolved_source(s).unwrap().value.reference_graph.clone();
    assert!(validate_references(&graph).is_empty());
    let topic = *graph
        .nodes
        .iter()
        .find(|(_, n)| n.kind == "Topic")
        .unwrap()
        .0;
    graph
        .edges
        .iter_mut()
        .find(|edge| edge.usage == ReferenceUse::EndnoteCall)
        .unwrap()
        .source = topic;
    graph
        .edges
        .iter_mut()
        .find(|edge| edge.usage == ReferenceUse::EndnoteBacklink)
        .unwrap()
        .owner = Some(topic);
    let errors = validate_references(&graph);
    assert!(errors.iter().any(|e| e.code == "wrong_source_kind"));
    assert!(errors.iter().any(|e| e.code == "wrong_owner_kind"));
}

fn policy_projection(case: &str, policy: &str) -> EngineResult<PandocProjection> {
    let (mut e, doc, _, _) = opened(&support::fixture(case), 8_000_000);
    let ed = e.build_editorial(doc, Default::default())?.value;
    let profile = serde_json::from_value(serde_json::json!({"rules":[
        {"source":{"category":"paragraph","name":"Drop"},"target":{"kind":"Delete"}},
        {"source":{"category":"character","name":"Strong"},"target":{"kind":"Strong"}}
    ]}))
    .unwrap();
    let map = e
        .apply_mapping_with(
            ed,
            MappingRequest {
                profile,
                references: serde_json::from_value(policy.into()).unwrap(),
            },
        )?
        .value;
    let prep = e.prepare_pandoc(map, Default::default())?.value;
    e.to_pandoc(prep.id, vec![])
}

#[test]
fn scoped_policy_preserves_formatted_labels_and_counts_each_native_source_once() {
    let out = policy_projection("pandoc-policy-links", "keep-text").unwrap();
    let mut counts = std::collections::BTreeMap::new();
    for d in &out.diagnostics {
        assert!(matches!(d.severity, Severity::Warning));
        assert_eq!(d.part.as_deref(), Some("Stories/Main.xml"));
        assert!(d.locator.is_some());
        *counts.entry(d.code.as_str()).or_insert(0) += 1;
    }
    assert_eq!(
        counts,
        [
            ("link-page-number-text", 1),
            ("link-removed-excluded-target", 2),
            ("link-removed-mapping-removed-target", 1),
            ("link-removed-non-portable-target", 7),
            ("link-removed-page-destination", 1),
            ("link-removed-source-document", 3),
            ("link-removed-unresolved-target", 1),
            ("link-without-text", 2),
        ]
        .into_iter()
        .collect()
    );
    let ast = out.value.ast;
    assert!(!ast.to_string().contains("idmlSource") && !ast.to_string().contains("idmlAnchor"));
    let inlines: Vec<_> = ast["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["c"].as_array().into_iter().flatten())
        .collect();
    let links: Vec<_> = inlines.iter().filter(|v| v["t"] == "Link").collect();
    let hrefs: Vec<_> = links
        .iter()
        .map(|v| v["c"][2][0].as_str().unwrap())
        .collect();
    assert_eq!(
        hrefs,
        [
            "https://example.test/report",
            "HTTP://example.test/",
            "mailto:a@example.test",
            "https://example.test/view?name=Other.indd",
            "mailto:?to=reader@example.test",
            "#local",
            "#local"
        ]
    );
    for label in [
        "label3",
        "label4",
        "continued",
        "label5",
        "label6",
        "label7",
    ] {
        assert!(
            inlines
                .iter()
                .any(|v| v["t"] == "Strong" && v["c"][0]["c"] == label),
            "{label}: {ast}"
        );
    }
    assert_eq!(links.last().unwrap()["c"][1][0]["c"], "37");
}

#[test]
fn scoped_strict_refuses_unusable_targets_and_transcribed_page_numbers() {
    for (case, reason) in [
        ("pandoc-policy-strict", "unresolved-target"),
        ("pandoc-policy-pagination", "page-number-text"),
    ] {
        let err = policy_projection(case, "strict").unwrap_err();
        assert_eq!(err.code(), "unresolved_pandoc_link");
        let d = err.diagnostic().unwrap();
        assert!(d.message.contains(reason), "{d:?}");
        assert_eq!(d.part.as_deref(), Some("Stories/Main.xml"));
        assert!(d.locator.is_some());
    }
}

#[test]
fn scoped_policy_leaves_unresolved_notes_and_index_markers_blocking() {
    for (case, code) in [
        ("pandoc-policy-note", "invalid_pandoc_relation"),
        ("pandoc-policy-index", "unresolved_pandoc_index"),
    ] {
        let error = policy_projection(case, "keep-text").unwrap_err();
        assert_eq!(error.code(), code);
    }
}

fn reviewed_loss(case: &str, code: &str) -> Value {
    let out = policy_projection(case, "keep-text").unwrap();
    let [warning] = &out.diagnostics[..] else {
        panic!(
            "expected one warning for {case}, found {:?}",
            out.diagnostics
        );
    };
    assert_eq!(warning.code, code);
    assert_eq!(warning.part.as_deref(), Some("Stories/Main.xml"));
    assert!(matches!(warning.severity, Severity::Warning) && warning.locator.is_some());
    let err = policy_projection(case, "strict").unwrap_err();
    assert_eq!(err.code(), "unresolved_pandoc_link");
    let d = err.diagnostic().unwrap();
    assert!(d.message.contains(code));
    assert_eq!((&d.part, d.locator), (&warning.part, warning.locator));
    out.value.ast["blocks"].clone()
}

#[test]
fn scoped_reviewed_external_destination_removed_by_mapping() {
    let blocks = reviewed_loss(
        "pandoc-policy-reviewed-deleted-url",
        "link-removed-mapping-removed-target",
    );
    assert_eq!(
        blocks,
        serde_json::json!([{"t":"Para","c":[{"t":"Str","c":"retained"}]}])
    );
}

#[test]
fn scoped_reviewed_decoded_host_and_mail_domain() {
    for case in [
        "pandoc-policy-reviewed-host",
        "pandoc-policy-reviewed-mail",
        "pandoc-policy-reviewed-leading-mark",
    ] {
        let blocks = reviewed_loss(case, "link-removed-non-portable-target");
        assert_eq!(
            blocks,
            serde_json::json!([{"t":"Para","c":[{"t":"Str","c":"retained"}]}])
        );
    }
}

#[test]
fn scoped_reviewed_whitespace_only_fragments_stay_as_prose() {
    let blocks = reviewed_loss("pandoc-policy-reviewed-whitespace", "link-without-text");
    assert_eq!(
        blocks,
        serde_json::json!([
            {"t":"Para","c":[{"t":"Space"}]}, {"t":"Para","c":[{"t":"Str","c":"\u{a0}"}]}
        ])
    );
}

#[test]
fn scoped_reviewed_valid_destinations_and_mixed_whitespace() {
    for policy in ["strict", "keep-text"] {
        let out = policy_projection("pandoc-policy-reviewed-controls", policy).unwrap();
        assert!(out.diagnostics.is_empty());
        let blocks = out.value.ast["blocks"].as_array().unwrap();
        let links: Vec<_> = blocks
            .iter()
            .flat_map(|b| b["c"].as_array().unwrap())
            .filter(|i| i["t"] == "Link")
            .collect();
        assert_eq!(
            links
                .iter()
                .map(|i| i["c"][2][0].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "https://%65xample.test:443/path",
                "mailto:reader+local@example.test",
                "mailto:%22a%2Cb%22@example.test",
                "mailto:user@%5BIPv6:2001:db8::1%5D",
            ]
        );
        assert_eq!(
            links[0]["c"][1],
            serde_json::json!([{"t":"Space"},{"t":"Str","c":"earlier"},{"t":"Space"}])
        );
        assert_eq!(blocks[1]["c"], serde_json::json!([{"t":"Space"}]));
    }
}

#[test]
fn scoped_reviewed_mail_domain_preserves_nonleading_combining_marks() {
    for policy in ["keep-text", "strict"] {
        let out = policy_projection("pandoc-policy-reviewed-unicode", policy).unwrap();
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(out.value.ast["blocks"][1]["c"][0]["t"], "Link");
        let link = &out.value.ast["blocks"][0]["c"][0];
        assert_eq!(link["t"], "Link");
        assert_eq!(
            link["c"][2][0],
            "mailto:user@%E0%A4%B9%E0%A4%BF%E0%A4%A8%E0%A5%8D%E0%A4%A6%E0%A5%80.example"
        );
    }
}
