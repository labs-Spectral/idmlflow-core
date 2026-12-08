use idmlflow_core::{Limits, ResourceManifest};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, process::Command};

fn corpus_case(name: &str) -> Value {
    let corpus: Value =
        serde_json::from_str(include_str!("../../../../../tests/fixtures/index.json")).unwrap();
    corpus.get(name).expect("registered synthetic case").clone()
}

pub fn fixture(name: &str) -> Vec<u8> {
    let case = corpus_case(name);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures");
    let output = Command::new("python3")
        .arg(root.join(case["generator"].as_str().unwrap()))
        .arg(name)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&output.stdout)),
        case["sha256"].as_str().unwrap()
    );
    output.stdout
}

pub fn manifest(name: &str) -> ResourceManifest {
    serde_json::from_value(corpus_case(name)["manifest"].clone()).unwrap()
}

pub fn test_limits() -> Limits {
    serde_json::from_value(
        json!({"maxPackageBytes":8192,"maxEntries":16,"maxPartBytes":4096,
        "maxExpandedBytes":8192,"maxXmlDepth":16,"maxXmlNodes":64,"maxXmlTextBytes":4096,
        "maxMediaCacheBytes":8192,"maxArtifactBytes":8192}),
    )
    .unwrap()
}
