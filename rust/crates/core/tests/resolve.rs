mod support;
use idmlflow_core::*;
use support::{fixture, manifest, test_limits};

fn options(entry: &str) -> CompatibilityOptions {
    CompatibilityOptions {
        entrypoint: entry.into(),
        ..Default::default()
    }
}
fn open(case: &str, storage: u64) -> (Engine, DocumentId, CompoundId) {
    let mut limits = test_limits();
    limits.max_package_bytes = 100000.try_into().unwrap();
    limits.max_part_bytes = 100000.try_into().unwrap();
    limits.max_expanded_bytes = 100000.try_into().unwrap();
    limits.max_xml_nodes = 10000.try_into().unwrap();
    limits.max_xml_text_bytes = 100000.try_into().unwrap();
    limits.max_artifact_bytes = storage.try_into().unwrap();
    let mut e = Engine::new();
    let doc = e
        .open(&fixture(case), manifest(case), limits)
        .unwrap()
        .value;
    let compound = e.build_compound(doc, options("P002")).unwrap().value;
    (e, doc, compound)
}

#[test]
fn resolves_roots_and_hidden_technical_anchors_once() {
    let (mut engine, doc, compound) = open("ordered-stories", 1_000_000);
    let original_hash = engine
        .package_metadata(doc)
        .unwrap()
        .value
        .source_hash
        .clone();
    let stage = engine
        .build_sorted(compound, options("P003"))
        .unwrap()
        .value;
    let resolved = engine.resolved_source(stage).unwrap().value;
    let expected_ids = ["main", "anchored", "end", "upper", "lower", "xml"];
    assert_eq!(resolved.story_order, expected_ids);
    assert_eq!(resolved.source_hash, original_hash);
    let view = engine.compound_document(compound).unwrap().value;
    let id = |index: SafeInteger| {
        let n = &view.nodes[index.get() as usize];
        engine
            .xml_part(doc, &view.parts[n.part.get() as usize])
            .unwrap()
            .value
            .nodes[n.source_node.get() as usize]
            .attribute(None, "Self")
    };
    assert_eq!(id(resolved.backing_stories[0]), Some("back"));
    let placed: Vec<_> = resolved
        .ordered_nodes
        .iter()
        .filter_map(|p| id(p.node))
        .collect();
    assert_eq!(placed.iter().filter(|&&s| s == "figure").count(), 1);
    assert!(placed.contains(&"master-group") && !placed.contains(&"master-only"));
    let edges: Vec<_> = resolved
        .relations
        .iter()
        .map(|r| (r.kind, id(r.source), r.target.and_then(id), r.number))
        .collect();
    assert!(edges.contains(&(RelationKind::Endnote, Some("call"), Some("range"), Some(7))));
    assert!(
        edges
            .iter()
            .any(|(kind, source, ..)| *kind == RelationKind::PaginationNote
                && *source == Some("pagination"))
    );
    assert!(
        edges
            .iter()
            .any(|(kind, source, ..)| *kind == RelationKind::RevisionNote
                && *source == Some("review"))
    );
    assert!(
        edges
            .iter()
            .any(|(kind, source, ..)| *kind == RelationKind::Footnote && *source == Some("foot"))
    );
    let chain: Vec<_> = resolved
        .frames
        .iter()
        .filter(|f| f.story.and_then(id) == Some("main"))
        .map(|f| {
            (
                id(f.node),
                f.previous.and_then(id),
                f.next.and_then(id),
                f.layer.and_then(id),
            )
        })
        .collect();
    assert_eq!(
        chain,
        [
            (Some("origin"), None, Some("continued"), Some("visible")),
            (Some("continued"), Some("origin"), None, Some("hidden"))
        ]
    );
    engine.release_stage(StageRef::Compound(compound)).unwrap();
    assert_eq!(
        engine.resolved_source(stage).unwrap_err().code(),
        "invalid_handle"
    );
    assert_eq!(
        engine.source_bytes(doc).unwrap().value,
        fixture("ordered-stories")
    );
}

#[test]
fn applies_source_scoped_workspace_decisions_and_entrypoint_tolerance() {
    let (mut e, _, compound) = open("ordered-stories", 1_000_000);
    let opts = options("P003");
    let boundary = e
        .before_workspace_filter(compound, opts.clone())
        .unwrap()
        .value;
    let edge = boundary
        .objects
        .iter()
        .find(|o| o.source.native_id.as_deref() == Some("edge"))
        .unwrap();
    assert!(!edge.native_on_workspace);
    let mut policy = WorkspacePolicy {
        compound,
        generation: boundary.generation,
        decisions: vec![WorkspaceDecision {
            source: edge.source.clone(),
            on_workspace: true,
        }],
    };
    let selected = e
        .build_sorted_with_workspace(compound, opts.clone(), &policy)
        .unwrap()
        .value;
    assert!(
        e.resolved_source(selected)
            .unwrap()
            .value
            .story_order
            .contains(&"marginal".into())
    );
    let tolerant = e.build_sorted(compound, options("P001")).unwrap().value;
    assert!(
        e.resolved_source(tolerant)
            .unwrap()
            .value
            .story_order
            .contains(&"marginal".into())
    );
    let mut fixed = options("P002");
    fixed.overrides.insert("fixed-layout".into(), true.into());
    let fixed = e.before_workspace_filter(compound, fixed).unwrap().value;
    let layout = fixed
        .objects
        .iter()
        .find(|o| o.source.native_id.as_deref() == Some("origin"))
        .unwrap()
        .layout
        .as_ref()
        .unwrap();
    assert_eq!(
        (layout.left, layout.top, layout.width, layout.height),
        (Some(20.0), Some(120.0), Some(10.0), Some(5.0))
    );
    policy.generation = 0.try_into().unwrap();
    assert_eq!(
        e.build_sorted_with_workspace(compound, opts.clone(), &policy)
            .unwrap_err()
            .code(),
        "stale_workspace_policy"
    );
    policy.generation = boundary.generation;
    policy.decisions[0].source.native_id = Some("invented".into());
    assert_eq!(
        e.build_sorted_with_workspace(compound, opts, &policy)
            .unwrap_err()
            .code(),
        "unknown_workspace_source"
    );
}

#[test]
fn preserves_ambiguous_storyid_without_selecting_the_first_target() {
    let (mut e, _, compound) = open("ambiguous-story-id", 1_000_000);
    let sorted = e.build_sorted(compound, options("P003")).unwrap();
    assert!(
        sorted
            .diagnostics
            .iter()
            .any(|d| d.code == "MULT_StoryID" && d.locator.is_some())
    );
    assert!(
        !e.resolved_source(sorted.value)
            .unwrap()
            .value
            .story_order
            .contains(&"anchored".into())
    );
}

#[test]
fn bounds_derived_records_before_publishing_sorted_handle() {
    let (mut e, _, compound) = open("wide-figure-ref", 240_000);
    assert!(e.before_workspace_filter(compound, options("P003")).is_ok());
    assert_eq!(
        e.build_sorted(compound, options("P003"))
            .unwrap_err()
            .code(),
        "limit_exceeded"
    );
    assert!(e.compound_document(compound).is_ok());
    let (mut e, _, compound) = open("wide-figure-ref", 2_000_000);
    let sorted = e.build_sorted(compound, options("P003")).unwrap().value;
    let resolved = e.resolved_source(sorted).unwrap().value;
    let figure = resolved
        .relations
        .iter()
        .find(|edge| edge.kind == RelationKind::FigureRef)
        .unwrap()
        .target
        .unwrap();
    assert_eq!(
        resolved
            .ordered_nodes
            .iter()
            .filter(|placement| placement.node == figure)
            .count(),
        700
    );
    assert_eq!(
        resolved
            .relations
            .iter()
            .filter(|e| e.kind == RelationKind::FigureRef && e.target.is_some())
            .count(),
        700
    );
}

#[test]
fn keeps_break_and_unresolved_figure_marker_after_relocating_a_split_filename() {
    let (mut e, doc, c) = open("split-figure-ref", 1_000_000);
    let sorted = e.build_sorted(c, options("P003")).unwrap();
    assert!(sorted.diagnostics.iter().any(|d| d.code == "NO_Figure"));
    let resolved = e.resolved_source(sorted.value).unwrap().value;
    let compound = e.compound_document(c).unwrap().value;
    let mut events = vec![];
    for placed in &resolved.ordered_nodes {
        let v = &compound.nodes[placed.node.get() as usize];
        let xml = &e
            .xml_part(doc, &compound.parts[v.part.get() as usize])
            .unwrap()
            .value
            .nodes[v.source_node.get() as usize];
        if xml.attribute(None, "Self") == Some("figure") {
            events.push("plate")
        }
        if xml.element_name().is_some_and(|n| n.local == "Br") {
            events.push("break")
        }
        if let XmlNodeKind::Text { value } = &xml.kind
            && value == "missing.tif"
        {
            events.push("unresolved")
        }
    }
    assert_eq!(events, ["plate", "break", "unresolved"]);
}

#[test]
fn technical_markers_keep_provenance_without_becoming_repeated_body_text() {
    let (mut e, doc, c) = open("ordered-stories", 1_000_000);
    let sorted = e.build_sorted(c, options("P003")).unwrap().value;
    let r = e.resolved_source(sorted).unwrap().value;
    let view = e.compound_document(c).unwrap().value;
    let xml = |i: SafeInteger| {
        let n = &view.nodes[i.get() as usize];
        &e.xml_part(doc, &view.parts[n.part.get() as usize])
            .unwrap()
            .value
            .nodes[n.source_node.get() as usize]
    };
    let marker = r
        .relations
        .iter()
        .find(|r| r.kind == RelationKind::StoryId)
        .unwrap();
    assert_eq!(marker.value.as_deref(), Some("key"));
    assert_eq!(
        xml(marker.source).attribute(None, "AppliedConditions"),
        Some("Condition/StoryID")
    );
    assert!(
        !r.ordered_nodes
            .iter()
            .any(|n| matches!(&xml(n.node).kind,XmlNodeKind::Text{value} if value=="key"))
    );
    let figure = r
        .ordered_nodes
        .iter()
        .find(|p| xml(p.node).attribute(None, "Self") == Some("figure"))
        .unwrap();
    assert_eq!(
        xml(r.ordered_nodes[figure.parent.unwrap().get() as usize].node)
            .attribute(None, "AppliedConditions"),
        Some("Condition/FigureRef")
    );
}

#[test]
fn honors_explicit_group_decision_and_keeps_its_unfiltered_descendants() {
    let (mut e, _, c) = open("ordered-stories", 1_000_000);
    let ws = e.before_workspace_filter(c, options("P003")).unwrap().value;
    let source = ws
        .objects
        .iter()
        .find(|o| o.source.native_id.as_deref() == Some("group"))
        .unwrap()
        .source
        .clone();
    let policy = WorkspacePolicy {
        compound: c,
        generation: ws.generation,
        decisions: vec![WorkspaceDecision {
            source,
            on_workspace: false,
        }],
    };
    let s = e
        .build_sorted_with_workspace(c, options("P003"), &policy)
        .unwrap()
        .value;
    let r = e.resolved_source(s).unwrap().value;
    assert!(!r.story_order.iter().any(|s| s == "upper" || s == "lower"));
    assert!(
        r.workspace
            .objects
            .iter()
            .any(|o| o.source.native_id.as_deref() == Some("upper-frame"))
    );
}

#[test]
fn distinguishes_fixed_layout_page_from_source_page_and_resolves_combiref_and_backing_tag() {
    let (mut e, doc, c) = open("relations-geometry", 1_000_000);
    let mut fixed = options("P002");
    fixed.overrides.insert("fixed-layout".into(), true.into());
    fixed
        .overrides
        .insert("output-items-not-on-workspace".into(), true.into());
    let s = e.build_sorted(c, fixed).unwrap().value;
    let r = e.resolved_source(s).unwrap().value;
    let view = e.compound_document(c).unwrap().value;
    let id = |i: SafeInteger| {
        let n = &view.nodes[i.get() as usize];
        e.xml_part(doc, &view.parts[n.part.get() as usize])
            .unwrap()
            .value
            .nodes[n.source_node.get() as usize]
            .attribute(None, "Self")
    };
    let layout = r
        .workspace
        .objects
        .iter()
        .find(|o| id(o.node) == Some("rotated"))
        .unwrap()
        .layout
        .as_ref()
        .unwrap();
    assert_eq!(layout.page.and_then(id), Some("pg2"));
    assert_eq!(
        (layout.rotation_degrees, layout.left, layout.top),
        (Some(90.), Some(110.), Some(112.))
    );
    assert!(
        r.relations
            .iter()
            .any(|edge| edge.kind == RelationKind::PageReference
                && edge.target.and_then(id) == Some("pg"))
    );
    assert!(
        r.relations
            .iter()
            .any(|edge| edge.kind == RelationKind::XmlContent
                && edge.target.and_then(id) == Some("figure"))
    );
    assert!(
        r.relations
            .iter()
            .any(|edge| edge.kind == RelationKind::StoryRef
                && edge.value.as_deref() == Some("drawn")
                && edge.target.and_then(id) == Some("combo"))
    );
    let combo: Vec<_> = r
        .ordered_nodes
        .iter()
        .filter(|n| id(n.node) == Some("combo"))
        .collect();
    assert_eq!(combo.len(), 1);
    assert!(combo[0].parent.is_some());
}

fn source_node(e: &Engine, doc: DocumentId, c: CompoundId, node: SafeInteger) -> &XmlNode {
    let view = e.compound_document(c).unwrap().value;
    let v = &view.nodes[node.get() as usize];
    &e.xml_part(doc, &view.parts[v.part.get() as usize])
        .unwrap()
        .value
        .nodes[v.source_node.get() as usize]
}

#[test]
fn keeps_distinct_figure_placements_at_both_native_hosts() {
    let (mut e, doc, c) = open("repeat-figure-hosts", 1_000_000);
    let s = e.build_sorted(c, options("P003")).unwrap().value;
    let r = e.resolved_source(s).unwrap().value;
    let id = |n| source_node(&e, doc, c, n).attribute(None, "Self");
    let placed: Vec<_> = r
        .ordered_nodes
        .iter()
        .filter(|p| id(p.node) == Some("figure"))
        .collect();
    let hosts: Vec<_> = placed
        .iter()
        .map(|p| {
            p.parent
                .and_then(|parent| id(r.ordered_nodes[parent.get() as usize].node))
        })
        .collect();
    assert_eq!(hosts, [Some("first-host"), Some("second-host")]);
    assert_eq!(placed[0].node, placed[1].node);
}

#[test]
fn rejects_a_figure_cycle_on_the_active_placement_path() {
    let (mut e, doc, c) = open("cyclic-figure", 1_000_000);
    let err = e.build_sorted(c, options("P003")).unwrap_err();
    assert_eq!(err.code(), "source_placement_cycle");
    assert!(err.diagnostic().unwrap().locator.is_some());
    assert_eq!(e.source_bytes(doc).unwrap().value, fixture("cyclic-figure"));
}

#[test]
fn selects_the_first_kombiref_priority_class_before_source_order() {
    let (mut e, doc, c) = open("kombiref-precedence", 2_000_000);
    let s = e.build_sorted(c, options("P003")).unwrap().value;
    let r = e.resolved_source(s).unwrap().value;
    let id = |n| source_node(&e, doc, c, n).attribute(None, "Self");
    for (name, expected) in [
        ("drawnpiece", "uri-group"),
        ("solo", "label-group"),
        ("drawn", "standalone-drawn"),
        ("outline", "only-label"),
        ("image", "late-linked"),
    ] {
        let edge = r
            .relations
            .iter()
            .find(|x| x.kind == RelationKind::StoryRef && x.value.as_deref() == Some(name))
            .unwrap();
        assert_eq!(edge.target.and_then(id), Some(expected), "{name}");
    }
    let parent_id = |p: &ResolvedNode| {
        p.parent
            .and_then(|n| id(r.ordered_nodes[n.get() as usize].node))
    };
    let children: Vec<_> = r
        .ordered_nodes
        .iter()
        .filter(|p| parent_id(p) == Some("uri-group"))
        .filter_map(|p| id(p.node))
        .collect();
    assert_eq!(children, ["group-child", "caption-frame"]);
    assert!(
        r.ordered_nodes
            .iter()
            .any(|p| id(p.node) == Some("uri-group") && parent_id(p) == Some("host-drawnpiece"))
    );
}

#[test]
fn consumes_self_storyref_content_and_preserves_the_native_relation() {
    let (mut e, doc, c) = open("self-story-ref", 1_000_000);
    let s = e.build_sorted(c, options("P003")).unwrap().value;
    let r = e.resolved_source(s).unwrap().value;
    let host = r
        .ordered_nodes
        .iter()
        .position(|p| {
            source_node(&e, doc, c, p.node).attribute(None, "Self") == Some("self-marker")
        })
        .unwrap();
    assert!(
        !r.ordered_nodes
            .iter()
            .any(|p| p.parent.is_some_and(|parent| parent.get() as usize == host))
    );
    assert!(!r.ordered_nodes.iter().any(
        |p| matches!(&source_node(&e,doc,c,p.node).kind,XmlNodeKind::Text{value} if value=="own")
    ));
    let edge = r
        .relations
        .iter()
        .find(|x| x.kind == RelationKind::StoryRef && x.value.as_deref() == Some("own"))
        .unwrap();
    assert_eq!(
        edge.target
            .and_then(|n| source_node(&e, doc, c, n).attribute(None, "Self")),
        Some("main")
    );
}

#[test]
fn conventional_inline_story_keeps_its_storyref_marker() {
    let (mut e, doc, c) = open("conventional-story-ref", 1_000_000);
    let s = e.build_sorted(c, options("P003")).unwrap();
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d.code == "ConventionallyAnchored")
    );
    let r = e.resolved_source(s.value).unwrap().value;
    let marker = r
        .relations
        .iter()
        .find(|x| x.kind == RelationKind::StoryRef && x.value.as_deref() == Some("key"))
        .unwrap();
    assert!(r.ordered_nodes.iter().any(|p| p.node == marker.source));
    assert_eq!(
        marker
            .target
            .and_then(|n| source_node(&e, doc, c, n).attribute(None, "Self")),
        Some("inline")
    );
}

#[test]
fn groups_on_truncated_decimal_spelling_before_comparing_x() {
    let (mut e, _, c) = open("decimal-group", 1_000_000);
    let s = e.build_sorted(c, options("P003")).unwrap().value;
    let ids = &e.resolved_source(s).unwrap().value.story_order;
    let grouped: Vec<_> = ids
        .iter()
        .filter(|s| s.as_str() == "lower" || s.as_str() == "upper")
        .map(String::as_str)
        .collect();
    assert_eq!(grouped, ["lower", "upper"]);
}

#[test]
fn charges_repeated_parsing_of_long_shared_transforms() {
    let (mut e, _, c) = open("shared-geometry-work", 650_000);
    assert_eq!(
        e.build_sorted(c, options("P003")).unwrap_err().code(),
        "limit_exceeded"
    );
    assert!(e.compound_document(c).is_ok());
    let (mut e, _, c) = open("shared-geometry-work", 3_000_000);
    assert!(e.build_sorted(c, options("P003")).is_ok());
}
