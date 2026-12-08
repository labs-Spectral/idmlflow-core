mod support;
use idmlflow_core::*;
use serde_json::{Value, json};

fn input(bytes: &[u8], off_workspace: bool) -> (Engine, TaggedId) {
    input_budget(bytes, off_workspace, 30_000_000)
}
fn input_budget(bytes: &[u8], off_workspace: bool, artifact: u64) -> (Engine, TaggedId) {
    let mut engine = Engine::new();
    let mut limits = support::test_limits();
    limits.max_package_bytes = 2_000_000.try_into().unwrap();
    limits.max_expanded_bytes = 4_000_000.try_into().unwrap();
    limits.max_part_bytes = 2_000_000.try_into().unwrap();
    limits.max_entries = 500.try_into().unwrap();
    limits.max_xml_depth = 128.try_into().unwrap();
    limits.max_xml_nodes = 100_000.try_into().unwrap();
    limits.max_xml_text_bytes = 4_000_000.try_into().unwrap();
    limits.max_artifact_bytes = artifact.try_into().unwrap();
    let doc = engine
        .open(bytes, support::manifest("hub-properties"), limits)
        .unwrap()
        .value;
    let mut opts = CompatibilityOptions::default();
    opts.overrides
        .insert("output-items-not-on-workspace".into(), off_workspace.into());
    let comp = engine.build_compound(doc, opts.clone()).unwrap().value;
    let sorted = engine.build_sorted(comp, opts.clone()).unwrap().value;
    let tagged = engine.to_tagged(sorted, opts).unwrap().value;
    (engine, tagged)
}

#[test]
fn preserves_property_dispositions_and_numeric_units() {
    let (engine, id) = input(&support::fixture("hub-properties"), true);
    let draft = serde_json::to_value(
        engine
            .project_hub_properties(id, &CompatibilityOptions::default())
            .unwrap()
            .value,
    )
    .unwrap();
    let summary = ["mapped", "declaredUnsupported", "ignored", "valueRules"]
        .map(|name| draft["inventory"][name].as_u64());
    assert_eq!(summary, [Some(181), Some(273), Some(7), Some(382)]);
    let rules = draft["catalog"].as_array().unwrap();
    let attrs = |name: &str| -> &Value {
        &rules.iter().find(|r| r["name"] == name).unwrap()["properties"]["attributes"]
    };
    let ink = attrs("C06Ink");
    assert_eq!(ink["xml:lang"], "fr-CA");
    assert_eq!(ink["css:font-family"], "Étude Serif");
    assert_eq!(ink["css:font-style"], "italic");
    assert_eq!(ink["css:font-size"], "11.1pt");
    assert_eq!(ink["css:color"], "#88A0C0");
    assert_eq!(attrs("C06Spot")["css:color"], "#FEDD00");
    assert_eq!(attrs("C06Spot")["css:font-style"], Value::Null);
    assert_eq!(attrs("C06Tint")["css:color"], "#C3CFDF");
    assert!(
        draft["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["properties"]["attributes"]["css:display"] == "none")
    );
    assert!(
        draft["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["properties"]["wrappers"] == json!(["numerator"]))
    );
}

#[test]
fn applies_version_context_unicode_casts_and_order() {
    let (e, id) = input(&support::fixture("hub-property-edges"), true);
    let mut options = CompatibilityOptions::default();
    options.overrides.insert("all-styles".into(), true.into());
    options
        .overrides
        .insert("numeric-font-weight-values".into(), true.into());
    let draft = e.project_hub_properties(id, &options).unwrap().value;
    let rule = |n: &str| {
        &draft
            .catalog
            .iter()
            .find(|r| r.name == n)
            .unwrap()
            .properties
    };
    assert_eq!(rule("Top").attributes["css:z-index"], "1");
    assert_eq!(rule("Bottom").attributes["css:z-index"], "2");
    let hidden = draft
        .nodes
        .iter()
        .find(|n| {
            n.properties
                .attributes
                .get("condition")
                .is_some_and(|v| v == "Print Internal")
        })
        .unwrap();
    assert_eq!(hidden.properties.attributes["css:display"], "none");
    assert_eq!(hidden.properties.attributes["remap"], "HiddenText");
    let u = rule("C06Unicode");
    assert_eq!(u.attributes["css:font-style"], "italic");
    assert_eq!(u.attributes["css:font-weight"], "bold normal");
    assert_eq!(u.attributes["css:letter-spacing"], "-0.00em");
    assert_eq!(u.attributes["css:color"], "#FFE800");
    assert!(!u.attributes.contains_key("xml:lang")); // NBSP is outside the XPath whitespace class.
    let a = &rule("C06Box").attributes;
    assert_eq!(
        a["css:background-image"],
        "linear-gradient(#104080, #FFE800)"
    );
    assert_eq!(a["css:padding-left"], "-1.05pt");
    assert_eq!(a["css:transform"], "scale(0.8, 0.5)");
    assert_eq!(a["css:text-decoration-line"], "line-through underline");
    let para = rule("C06Legacy");
    assert_eq!(para.attributes["css:line-height"], "12.1pt");
    assert_eq!(para.attributes["css:list-style-type"], "upper-roman");
    assert_eq!(para.attributes["css:display"], "list-item none");
    assert_eq!(para.tabs[0]["horizontal-position"], "10.1pt");
    assert_eq!(para.tabs[0]["align"], "center");
    assert!(!draft.catalog.iter().any(|r| r.native_name == "$ID/[None]"));
    let base = rule("C06Base");
    assert_eq!(base.attributes["css:font-weight"], "400");
    assert!(
        base.outcomes.iter().any(
            |o| matches!(o,PropertyOutcome::DeclaredUnsupported(t) if t.source_node.is_some())
        )
    );
    assert!(
        base.outcomes
            .iter()
            .any(|o| matches!(o,PropertyOutcome::Ignored(t) if t.rule_id=="X1001"))
    );
    options.overrides.insert("hub-version".into(), "1.0".into());
    let legacy = e.project_hub_properties(id, &options).unwrap().value;
    assert!(
        !legacy
            .catalog
            .iter()
            .any(|r| r.layout_type == "object" || r.name == "C06Base")
    );
    assert!(
        legacy
            .catalog
            .iter()
            .any(|r| r.name == "None" && r.layout_type == "cell")
    );
    let a = &legacy
        .catalog
        .iter()
        .find(|r| r.name == "C06Legacy")
        .unwrap()
        .properties
        .attributes;
    assert_eq!(a["list-type"], "NumberedList");
    assert!(!a.contains_key("css:list-style-type") && !a.contains_key("css:display"));
}

#[test]
fn rejects_invalid_numeric_and_limits_inherited_projection() {
    let (e, id) = input(&support::fixture("hub-property-invalid"), true);
    assert_eq!(
        e.project_hub_properties(id, &CompatibilityOptions::default())
            .unwrap_err()
            .code(),
        "invalid_property"
    );
    let (e, id) = input_budget(
        &support::fixture("hub-property-amplification"),
        true,
        400_000,
    );
    let mut options = CompatibilityOptions::default();
    options.overrides.insert("all-styles".into(), true.into());
    assert_eq!(
        e.project_hub_properties(id, &options).unwrap_err().code(),
        "limit_exceeded"
    );
    assert!(e.tagged_document(id).is_ok());
}

fn review_draft() -> HubDraft {
    let (e, id) = input(&support::fixture("hub-property-review"), true);
    e.project_hub_properties(id, &CompatibilityOptions::default())
        .unwrap()
        .value
}
fn review_rule<'a>(d: &'a HubDraft, name: &str) -> &'a HubRule {
    d.catalog.iter().find(|r| r.native_name == name).unwrap()
}

#[test]
fn budgets_repeated_inherited_numbering_start_before_copy() {
    let bytes = support::fixture("hub-property-list-budget");
    let (e, id) = input_budget(&bytes, true, 2_200_000);
    let result = e.project_hub_properties(id, &CompatibilityOptions::default());
    assert_eq!(
        result.as_ref().err().map(EngineError::code),
        Some("limit_exceeded")
    );
    assert!(e.tagged_document(id).is_ok());
    let (e, id) = input(&bytes, true);
    let d = e
        .project_hub_properties(id, &CompatibilityOptions::default())
        .unwrap()
        .value;
    assert_eq!(
        d.nodes
            .iter()
            .filter(|n| n
                .properties
                .attributes
                .get("hub:numbering-starts-at")
                .is_some_and(|s| s.len() == 50000))
            .count(),
        50
    );
}
#[test]
fn groups_each_native_styles_attribute_and_element_values_before_inheritance() {
    let d = review_draft();
    assert_eq!(
        review_rule(&d, "ParentReview").properties.attributes["css:padding-left"],
        "1pt 2pt"
    );
    assert_eq!(
        review_rule(&d, "ChildReview").properties.attributes["css:padding-left"],
        "3pt"
    );
    assert_eq!(
        review_rule(&d, "ReviewList").properties.attributes["css:display"],
        "list-item none"
    );
}
#[test]
fn matched_empty_clause_clears_inherited_display() {
    let d = review_draft();
    assert_eq!(
        review_rule(&d, "ParentReview").properties.attributes["css:display"],
        "none"
    );
    assert_eq!(
        review_rule(&d, "ChildReview").properties.attributes["css:display"],
        ""
    );
}
#[test]
fn weights_language_by_decoded_style_identity() {
    let d = review_draft();
    assert_eq!(
        review_rule(&d, "Body Copy").key.as_ref().unwrap().native_id,
        "ParagraphStyle/Body%20Copy"
    );
    assert_eq!(d.language.as_deref(), Some("it-IT"));
}
#[test]
fn distinguishes_xml_percentage_castability_from_domain_errors() {
    let (e, id) = input(&support::fixture("hub-property-review"), true);
    let d = e
        .project_hub_properties(id, &CompatibilityOptions::default())
        .unwrap()
        .value;
    assert!(
        !review_rule(&d, "InvalidPercent")
            .properties
            .attributes
            .contains_key("css:transform")
    );
    assert_eq!(
        review_rule(&d, "ValidPercent").properties.attributes["css:transform"],
        "scaleX(0.75)"
    );
    let (e, id) = input(&support::fixture("hub-property-percent-domain"), true);
    assert_eq!(
        e.project_hub_properties(id, &CompatibilityOptions::default())
            .unwrap_err()
            .code(),
        "invalid_property"
    );
}
#[test]
fn numbered_rules_emit_the_normalized_named_marker_and_exclude_the_sentinel() {
    let d = review_draft();
    assert_eq!(
        review_rule(&d, "ReviewList")
            .properties
            .attributes
            .get("hub:numbering-inline-stylename")
            .map(String::as_str),
        Some("Counter")
    );
    assert!(
        !review_rule(&d, "ReviewSentinel")
            .properties
            .attributes
            .contains_key("hub:numbering-inline-stylename")
    );
}

const ORDER_PROBES: &[(&str, &str, Option<&str>)] = &[
    ("ControlFirst", "css:border-top-left-radius", Some("2pt")),
    ("ControlFirst", "css:border-width", Some("3pt")),
    ("ControlLast", "css:border-top-left-radius", None),
    ("ControlLast", "css:border-width", None),
    (
        "InheritedControl",
        "css:border-top-left-radius",
        Some("6pt"),
    ),
    ("InheritedControl", "css:border-width", Some("7pt")),
    ("InheritedStroke", "css:border-top-left-radius", None),
    ("InheritedStroke", "css:border-width", None),
    ("RepeatedRadius", "css:border-top-left-radius", None),
    ("GroupedControl", "css:border-top-left-radius", Some("4pt")),
    ("RemoveColor", "css:border-color", None),
];

#[test]
fn follows_grouped_sibling_order_for_corners_and_strokes() {
    let (e, id) = input(&support::fixture("hub-property-order"), true);
    let draft = e
        .project_hub_properties(id, &CompatibilityOptions::default())
        .unwrap()
        .value;
    for &(rule, key, expected) in ORDER_PROBES {
        assert_eq!(
            review_rule(&draft, rule)
                .properties
                .attributes
                .get(key)
                .map(String::as_str),
            expected,
            "{rule}: {key}"
        );
    }
}

#[test]
fn rejects_castable_positive_infinity_in_percentages() {
    let (e, id) = input(&support::fixture("hub-property-positive-inf"), true);
    let result = e.project_hub_properties(id, &CompatibilityOptions::default());
    assert_eq!(
        result.as_ref().err().map(EngineError::code),
        Some("invalid_property")
    );
}

#[test]
fn qualifies_homonymous_emitted_rule_names_and_preserves_native_keys() {
    let (e, t) = input(&support::fixture("tables-style-review"), true);
    let h = e
        .project_hub_properties(t, &CompatibilityOptions::default())
        .unwrap()
        .value;
    let names: Vec<_> = h
        .catalog
        .iter()
        .filter(|r| r.native_name == "Shared")
        .map(|r| {
            (
                &r.name[..],
                r.key.as_ref().unwrap().native_id.as_str(),
                r.key.as_ref().unwrap().category,
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("table__Shared", "TableStyle/Shared", StyleCategory::Table),
            ("cell__Shared", "CellStyle/Shared", StyleCategory::Cell)
        ]
    );
}
