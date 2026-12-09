use super::{CompoundId, DocumentId, Engine, HubId};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

pub(super) fn read(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/compatibility")
        .join(name);
    serde_json::from_slice(&fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap()
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn candidate_output(reference: &Value, reference_version: &Value) -> Value {
    assert_eq!(&reference["versions"]["engineVersion"], reference_version);
    let mut expected = reference.clone();
    expected["versions"]["engineVersion"] = Value::from(env!("CARGO_PKG_VERSION"));
    expected
}

pub(super) fn stage(
    cases: &Value,
    scenario: &Value,
) -> (Engine, DocumentId, CompoundId, HubId, Vec<u8>) {
    let generator = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/synthetic/compatibility/generate.py");
    let output = Command::new("python3")
        .arg(generator)
        .arg(scenario["input"].as_str().unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut limits = cases["limits"].clone();
    if let Some(overrides) = scenario["limits"].as_object() {
        limits.as_object_mut().unwrap().extend(overrides.clone());
    }
    let opts = || serde_json::from_value(cases["compatibility"].clone()).unwrap();
    let mut engine = Engine::new();
    let doc = engine
        .open(
            &output.stdout,
            serde_json::from_value(cases["manifest"].clone()).unwrap(),
            serde_json::from_value(limits).unwrap(),
        )
        .unwrap()
        .value;
    let compound = engine.build_compound(doc, opts()).unwrap().value;
    let sorted = engine.build_sorted(compound, opts()).unwrap().value;
    let tagged = engine.to_tagged(sorted, opts()).unwrap().value;
    let hub = engine.to_hub(tagged, opts()).unwrap().value;
    (engine, doc, compound, hub, output.stdout)
}
