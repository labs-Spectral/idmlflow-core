use idmlflow_core::{CompoundId, DocumentId, Engine, HubId, StageRef};
use serde_json::{Value, json};

#[path = "support/compatibility.rs"]
mod support;

fn record(output: impl serde::Serialize) -> Value {
    let mut result = serde_json::to_value(output).unwrap();
    for row in result["value"]["artifacts"].as_array_mut().unwrap() {
        let fields = row.as_object_mut().unwrap();
        for field in ["byteLength", "sha256"] {
            assert!(
                !fields.contains_key(field),
                "artifact already contains {field}"
            );
        }
        let bytes: Vec<u8> = serde_json::from_value(fields.remove("bytes").unwrap()).unwrap();
        fields.insert("byteLength".into(), json!(bytes.len()));
        fields.insert("sha256".into(), json!(support::digest(&bytes)));
    }
    result
}

#[test]
#[should_panic(expected = "artifact already contains byteLength")]
fn rejects_length_field_collision() {
    record(json!({"value":{"artifacts":[{"bytes":[3,4],"byteLength":99}]}}));
}

#[test]
#[should_panic(expected = "artifact already contains sha256")]
fn rejects_digest_field_collision() {
    record(json!({"value":{"artifacts":[{"bytes":[3,4],"sha256":"existing"}]}}));
}

#[test]
fn matches_released_artifacts_and_failures() {
    let cases = support::read("cases.json");
    let golden = support::read("expected.json");
    assert_eq!(
        support::digest(include_bytes!(
            "../../../../tests/fixtures/compatibility/cases.json"
        )),
        "c0b3e1db1e0eeeebdc0277b72e70f5ac45e95df16da70220dc3a7ab5c8afbf43",
        "fixture inputs and complete request sequences"
    );
    let recorded = golden["scenarios"].as_array().unwrap();
    let scenarios = cases["scenarios"].as_array().unwrap();
    assert_eq!(recorded.len(), scenarios.len());
    let mixed = scenarios.iter().find(|s| s["id"] == "mixed").unwrap();
    let flags = mixed["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| {
            let opts = &cases["requests"][key.as_str().unwrap()]["options"];
            ["typography", "thinSpaces", "linebreaks"].map(|k| opts[k].as_bool().unwrap())
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(flags.len(), 8);
    for (scenario, expected) in scenarios.iter().zip(recorded) {
        assert_eq!(scenario["id"], expected["id"]);
        let (mut engine, doc, compound, hub, source) = support::stage(&cases, scenario);
        assert_eq!(expected["inputSha256"], support::digest(&source));
        let initial = engine.hub_document(hub).unwrap().value.xml.clone();
        assert_eq!(expected["hubSha256"], support::digest(&initial));
        let runs = expected["runs"].as_array().unwrap();
        let requests = scenario["requests"].as_array().unwrap();
        assert_eq!(runs.len(), requests.len());
        for (id, row) in requests.iter().zip(runs) {
            let request = &cases["requests"][id.as_str().unwrap()];
            let options = &request["options"];
            let result = match request["operation"].as_str().unwrap() {
                "toDocBook" => {
                    engine.to_docbook(hub, serde_json::from_value(options.clone()).unwrap())
                }
                "styles" => engine.styles(hub, serde_json::from_value(options.clone()).unwrap()),
                "statistics" => engine.artifacts(
                    StageRef::Compound(compound),
                    serde_json::from_value(options.clone()).unwrap(),
                ),
                other => panic!("unknown compatibility request {other}"),
            };
            assert_eq!(&row["key"], id);
            if let Some(error) = row.get("error") {
                assert_eq!(&serde_json::to_value(result.unwrap_err()).unwrap(), error);
            } else {
                let expected = support::candidate_output(&row["output"], &golden["engineVersion"]);
                assert_eq!(
                    record(result.unwrap()),
                    expected,
                    "{} / {id}",
                    scenario["id"]
                );
            }
            assert_eq!(engine.hub_document(hub).unwrap().value.xml, initial);
        }
        assert_eq!(engine.source_bytes(doc).unwrap().value, source);
    }
}

#[test]
fn detects_same_length_changes_to_text_or_markup() {
    let cases = support::read("cases.json");
    let golden = support::read("expected.json");
    let scenario = &cases["scenarios"][0];
    let (mut engine, _, _, hub, _) = support::stage(&cases, scenario);
    let row = &golden["scenarios"][0]["runs"][0];
    let options = cases["requests"][row["key"].as_str().unwrap()]["options"].clone();
    let mut run = || {
        engine
            .to_docbook(hub, serde_json::from_value(options.clone()).unwrap())
            .unwrap()
    };
    let original = record(run());
    let expected = support::candidate_output(&row["output"], &golden["engineVersion"]);
    assert_eq!(original, expected);

    for (from, to) in [("host-break", "host-BREAK"), ("<para ", "<pAra ")] {
        let mut changed = run();
        let bytes = &mut changed.value.artifacts[0].bytes;
        let start = bytes
            .windows(from.len())
            .position(|slice| slice == from.as_bytes())
            .unwrap();
        bytes[start..start + from.len()].copy_from_slice(to.as_bytes());
        assert_ne!(record(changed), expected, "undetected change to {from}");
    }
}
