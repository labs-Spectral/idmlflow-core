mod support;
use idmlflow_core::*;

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
        .open(bytes, support::manifest("tables"), limits)
        .unwrap()
        .value;
    let mut opts = CompatibilityOptions::default();
    opts.overrides
        .insert("output-items-not-on-workspace".into(), true.into());
    let c = e.build_compound(d, opts.clone()).unwrap().value;
    (e, d, c, opts)
}

#[test]
fn keeps_merged_cells_and_distinct_epub_alternatives() {
    let (mut engine, _, compound, opts) = opened(&support::fixture("tables"), 16_000_000);
    let sorted = engine.build_sorted(compound, opts.clone()).unwrap().value;
    let source = serde_json::to_value(engine.resolved_source(sorted).unwrap().value).unwrap();
    let table = &source["tables"][0];
    assert_eq!(
        table["cells"][1]["span"],
        serde_json::json!([2, 3]),
        "native row and column span"
    );
    assert_ne!(
        table["primary"]["source"],
        table["epubAlternative"]["source"]
    );
    let tagged = engine.to_tagged(sorted, opts.clone()).unwrap().value;
    let draft = engine.project_hub_properties(tagged, &opts).unwrap().value;
    let table = &serde_json::to_value(draft).unwrap()["tables"][0];
    assert_eq!(
        table["sections"][1]["rows"][0]["entries"][0]["attributes"]["nameend"],
        "c3"
    );
}

#[test]
fn rejects_excessive_declared_grid_and_overlapping_cells_without_releasing_parent() {
    for (name, code) in [
        ("tables-budget", "limit_exceeded"),
        ("tables-oversized-span", "limit_exceeded"),
        ("tables-overlap", "invalid_table"),
    ] {
        let (mut engine, _, c, opts) = opened(&support::fixture(name), 16_000_000);
        let result = engine.build_sorted(c, opts);
        assert_eq!(
            result.err().map(|e| e.code().to_string()),
            Some(code.into()),
            "{name}"
        );
        assert!(engine.compound_document(c).is_ok());
    }
}

fn stages(name: &str) -> (Engine, SortedId, TaggedId, CompatibilityOptions) {
    let (mut e, _, c, mut opts) = opened(&support::fixture(name), 16_000_000);
    opts.entrypoint = "P001".into();
    let s = e.build_sorted(c, opts.clone()).unwrap().value;
    let t = e.to_tagged(s, opts.clone()).unwrap().value;
    (e, s, t, opts)
}

#[test]
fn selects_table_styles_transparent_vertical_neighbors_and_lexical_roles() {
    let (e, _, t, o) = stages("tables-styles");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let table = &h.tables[0];
    assert_eq!(table.attributes["role"], "Blue_Gray");
    assert_eq!(
        table.sections[1].rows[1].entries[0].attributes["css:border-top-width"],
        "0pt"
    );
    assert_eq!(
        table.sections[1].rows[0].entries[0].attributes["role"],
        "Ink"
    );
}

#[test]
fn preserves_missing_dimensions_and_invalid_alternatives_before_projection() {
    let (e, s, t, o) = stages("tables-no-counts");
    let native = &e.resolved_source(s).unwrap().value.tables[0];
    assert!(native.header_rows.is_none());
    assert_eq!(native.cells.len(), 7);
    let h = e.project_hub_properties(t, &o).unwrap().value;
    assert!(h.tables[0].sections.iter().all(|s| s.rows.is_empty()));
    let (e, _, t, o) = stages("tables-invalid-alt");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    assert!(h.tables[0].alternative_files.is_empty() && h.tables[0].suppressed_spans.is_empty());
    assert_eq!(h.tables[0].alternative_spans.len(), 1);
    let (e, s, t, o) = stages("tables-missing-span");
    assert_eq!(
        e.project_hub_properties(t, &o).unwrap_err().code(),
        "invalid_table"
    );
    assert!(e.resolved_source(s).is_ok() && e.tagged_document(t).is_ok());
}

#[test]
fn keeps_caption_nested_placements_and_ordered_cell_reference_targets() {
    let (e, s, t, o) = stages("tables-caption");
    let resolved = e.resolved_source(s).unwrap().value;
    let model = &resolved.tables[0];
    assert!(model.caption.is_some());
    let cell = &model.cells[1];
    assert_eq!((cell.span.0.get(), cell.span.1.get()), (2, 3));
    assert_eq!(cell.content.len(), 2);
    assert!(matches!(model.rows[1].section, Some(TableSection::Body)));
    assert_eq!(model.rows[1].cells[0].get(), 1);
    let edge = resolved
        .reference_graph
        .edges
        .iter()
        .find(|edge| cell.references.contains(&edge.source))
        .unwrap();
    assert!(
        matches!(&edge.target,ReferenceTarget::Internal{node} if model.cells[0].references.contains(node))
    );
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let entry = &h.tables[0].sections[1].rows[0].entries[0];
    let tags = &e.tagged_document(t).unwrap().value.nodes;
    let mut texts = vec![];
    for root in &entry.content {
        let mut block = vec![];
        for (i, n) in tags.iter().enumerate() {
            let mut p = Some(i);
            while let Some(at) = p {
                if at == root.get() as usize {
                    if let Some(r) = n.run {
                        block.push(
                            resolved.paragraphs[r.paragraph.get() as usize].runs
                                [r.run.get() as usize]
                                .text
                                .as_str(),
                        );
                    }
                    break;
                }
                p = tags[at].parent.map(|n| n.get() as usize);
            }
        }
        texts.push(block);
    }
    assert_eq!(texts, vec![vec!["before ", "go", " after"], vec!["second"]]);
    let (e, s, t, o) = stages("tables-branches");
    let n = &e.resolved_source(s).unwrap().value.tables;
    let h = e.project_hub_properties(t, &o).unwrap().value;
    assert_eq!(n.len(), 2);
    assert_ne!(
        n[0].epub_alternative.as_ref().unwrap().source,
        n[1].epub_alternative.as_ref().unwrap().source
    );
    assert!(h.tables[0].alternative_files.is_empty());
    assert_eq!(h.tables[1].alternative_files[0].fileref, "inner.png");
}

#[test]
fn bounds_repeated_inherited_cell_roles_before_copying() {
    let (e, _, t, o) = stages("tables-unapplied-budget");
    assert!(
        e.project_hub_properties(t, &o).is_ok(),
        "the catalog alone fits"
    );
    let (e, s, t, o) = stages("tables-inherited-budget");
    assert_eq!(
        e.project_hub_properties(t, &o).unwrap_err().code(),
        "limit_exceeded"
    );
    assert!(e.tagged_document(t).is_ok() && e.resolved_source(s).is_ok());
}

#[test]
fn equal_stroke_priority_uses_the_opposite_style_only_for_higher_style_priority() {
    let (e, _, t, o) = stages("tables-style-tie");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let rows = &h.tables[0].sections[1].rows;
    assert_eq!(
        rows[2].entries[0].attributes["css:border-bottom-width"],
        "0pt"
    );
    let style = &h
        .catalog
        .iter()
        .find(|r| r.name == "Zero")
        .unwrap()
        .properties
        .attributes;
    assert_eq!(style["css:border-top-width"], "0pt");
    assert!(
        !style.contains_key("css:border-top-color") && !style.contains_key("css:border-top-style")
    );
}

#[test]
fn locates_each_alternative_fileref_in_its_own_text_range() {
    let (e, _, t, o) = stages("tables");
    let draft = e.project_hub_properties(t, &o).unwrap().value;
    let files = serde_json::to_value(&draft.tables[0].alternative_files).unwrap();
    assert_eq!(files[0]["fileref"], "view.JPG");
    assert_eq!(files[1]["fileref"], "map.png");
    let first = &files[0]["fragments"][0];
    let second = &files[1]["fragments"][0];
    assert_eq!(first["source"], second["source"]);
    assert_eq!(
        (first["startByte"].as_u64(), first["endByte"].as_u64()),
        (Some(0), Some(8))
    );
    assert_eq!(
        (second["startByte"].as_u64(), second["endByte"].as_u64()),
        (Some(8), Some(15))
    );
}

#[test]
fn review_skips_conditional_font_properties_in_both_epub_predicates() {
    let (e, _, t, o) = stages("tables-style-review");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let tags = &e.tagged_document(t).unwrap().value.nodes;
    for (table, file) in h.tables[1..].iter().zip(["first.png", "second.png"]) {
        assert_eq!(
            table
                .alternative_files
                .iter()
                .map(|f| f.fileref.as_str())
                .collect::<Vec<_>>(),
            [file]
        );
        assert_eq!(table.suppressed_spans, table.alternative_spans);
        let fragment = &table.alternative_files[0].fragments[0];
        assert!(tags[fragment.tagged_text.get() as usize].run.is_some());
    }
}
#[test]
fn review_retains_present_empty_tiff_alt_and_suppresses_span() {
    let (e, s, t, o) = stages("tables-style-review");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let native = &e.resolved_source(s).unwrap().value.tables[0];
    assert!(native.epub_alternative.is_some());
    let table = &h.tables[0];
    assert!(table.alternative_files.is_empty());
    assert_eq!(serde_json::to_value(table).unwrap()["hasAlternative"], true);
    assert_eq!(table.suppressed_spans.len(), 1);
}
#[test]
fn review_removes_duplicate_table_local_only_after_inheriting_edge() {
    let (e, _, t, o) = stages("tables-style-review");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let table = &h.tables[0];
    assert_eq!(
        table.sections[2].rows[0].entries[0].attributes["css:border-right-width"],
        "3pt"
    );
    assert!(!table.attributes.contains_key("css:border-right-width"));
}
#[test]
fn review_cross_layout_border_keys_and_qualified_roles() {
    let (e, _, t, o) = stages("tables-style-review");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let table = &h.tables[0];
    let header = &table.sections[0].rows[0].entries[0];
    assert!(
        !header.attributes.contains_key("css:border-top-style"),
        "first table rule supplies a zero edge"
    );
    let merged = &table.sections[1].rows[0].entries[0];
    assert_eq!(
        merged.attributes["css:border-right-width"], "0pt",
        "opposite homonym with higher style priority"
    );
    assert_eq!(header.attributes["role"], "cell__Shared");
    assert_eq!(table.attributes["role"], "table__Shared");
    let rules = h
        .catalog
        .iter()
        .filter(|r| r.native_name == "Shared")
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(rules, ["table__Shared", "cell__Shared"]);
}

#[test]
fn review_opposite_style_priority_can_select_a_later_homonym() {
    let (e, _, t, o) = stages("tables-style-order");
    let h = e.project_hub_properties(t, &o).unwrap().value;
    let rows = &h.tables[0].sections[1].rows;
    assert_eq!(rows[3].entries[0].attributes["css:border-top-width"], "0pt");
}

#[test]
fn review_generated_table_and_cell_append_native_reason() {
    let (mut e, _, c, opts) = opened(&support::fixture("tables-prior-reason"), 16_000_000);
    let sorted = e.build_sorted(c, opts.clone()).unwrap().value;
    let tagged = e.to_tagged(sorted, opts).unwrap().value;
    let nodes = &e.tagged_document(tagged).unwrap().value.nodes;
    for (name, reason) in [
        ("genTable", "table-source gp7"),
        ("genCell", "cell-source gp7"),
    ] {
        assert!(nodes.iter().any(|n| {
            n.name.as_ref().is_some_and(|q| q.local == name)
                && n.attributes
                    .get("{http://transpect.io/idml2xml}reason")
                    .is_some_and(|r| r == reason)
        }));
    }
}
