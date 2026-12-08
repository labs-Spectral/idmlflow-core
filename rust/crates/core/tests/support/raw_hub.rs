// A unit boundary because public IDML ingestion coalesces authored CDATA upstream.
use super::{CompoundId, DocumentId, Engine, HubId};
use serde_json::{Value, json};

#[path = "compatibility.rs"]
mod compatibility;

fn raw_observations() -> (Value, Value) {
    let cases = compatibility::read("cases.json");
    let spec = &cases["rawHub"];
    let (mut engine, doc, _, hub, source) = compatibility::stage(&cases, spec);
    let xml = spec["xml"].as_str().unwrap().as_bytes();
    let input = engine
        .documents
        .get_mut(&doc)
        .unwrap()
        .hubs
        .get_mut(&hub)
        .unwrap();
    input.xml = xml.to_vec();
    let mut runs = vec![];
    let mut articles = vec![];
    for key in spec["requests"].as_array().unwrap() {
        let options = cases["requests"][key.as_str().unwrap()]["options"].clone();
        let result = engine
            .to_docbook(hub, serde_json::from_value(options).unwrap())
            .unwrap();
        assert_eq!(result.value.artifacts.len(), 1);
        let article = &result.value.artifacts[0];
        articles.push(json!({"key":key,"article":std::str::from_utf8(&article.bytes).unwrap()}));
        runs.push(json!({"key":key, "output":result}));
        assert_eq!(engine.hub_document(hub).unwrap().value.xml, xml);
    }
    let input_hash = compatibility::digest(&source);
    let hub_hash = compatibility::digest(xml);
    assert_eq!(engine.source_bytes(doc).unwrap().value, source);
    (
        json!({"inputSha256":input_hash, "hubSha256":hub_hash, "articles":articles}),
        json!({"inputSha256":input_hash, "hubSha256":hub_hash, "runs":runs}),
    )
}

fn expected_observations() -> Value {
    let mut captured = compatibility::read("raw-hub-outputs.json");
    let baseline = compatibility::read("expected.json");
    for row in captured["runs"].as_array_mut().unwrap() {
        row["output"] = compatibility::candidate_output(&row["output"], &baseline["engineVersion"]);
    }
    captured
}

#[test]
fn raw_hub_cdata_matches_released_docbook() {
    let (articles, observations) = raw_observations();
    assert_eq!(articles, compatibility::read("raw-hub-articles.json"));
    assert_eq!(observations, expected_observations());
}

#[test]
fn raw_hub_cdata_detects_metadata_changes_with_identical_bytes() {
    let (_, actual) = raw_observations();
    let expected = expected_observations();
    assert_eq!(actual, expected);
    for (field, replacement) in [
        ("/value/artifacts/0/mediaType", json!("application/xml")),
        (
            "/diagnostics",
            json!([{"code":"extra","phase":"docbook","severity":"info","message":"Changed diagnostic","part":null,"locator":null}]),
        ),
        ("/value/effectiveOptions/values/typography", json!(true)),
    ] {
        let mut changed = actual.clone();
        let result = &mut changed["runs"][0]["output"];
        *result.pointer_mut(field).unwrap() = replacement;
        assert_eq!(
            result["value"]["artifacts"][0]["bytes"],
            expected["runs"][0]["output"]["value"]["artifacts"][0]["bytes"]
        );
        assert_ne!(changed, expected, "missed metadata change at {field}");
    }
}
