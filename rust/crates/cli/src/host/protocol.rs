//! The single private native helper exchange. Payloads borrow their native storage.
use crate::{Result, present};
use idmlflow_core::{
    Diagnostic, ImageConversionRequest, ImageDerivativeRefusal, ImageDerivativeSupplement,
    MathRequest, MathSupplement, PandocProjection, PreparationId, SafeInteger, Versions,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Math,
    Image,
    Write,
}
#[derive(Serialize)]
struct Envelope<'a, T> {
    version: u8,
    kind: Kind,
    config: &'a Value,
    data: &'a T,
}

pub(super) fn encode<T: Serialize>(
    kind: Kind,
    config: &Value,
    data: &T,
    limit: usize,
) -> Result<Vec<u8>> {
    struct Capped {
        bytes: Vec<u8>,
        limit: usize,
    }
    impl Write for Capped {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if b.len() > self.limit - self.bytes.len() {
                return Err(io::Error::other("Native request limit"));
            }
            self.bytes.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Capped {
        bytes: vec![],
        limit,
    };
    serde_json::to_writer(
        &mut writer,
        &Envelope {
            version: 1,
            kind,
            config,
            data,
        },
    )?;
    Ok(writer.bytes)
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MathData<'a> {
    pub id: PreparationId,
    pub generation: SafeInteger,
    pub model_hash: &'a str,
    pub profile_hash: &'a str,
    pub math_requests: &'a [MathRequest],
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ImageData<'a> {
    pub id: PreparationId,
    pub generation: SafeInteger,
    pub model_hash: &'a str,
    pub profile_hash: &'a str,
    pub request: &'a ImageConversionRequest,
    pub image_wasm_path: &'a Path,
    pub max_output_bytes: u64,
}
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum ImageReply {
    Derived {
        supplement: ImageDerivativeSupplement,
    },
    Refused {
        refusal: ImageDerivativeRefusal,
    },
}
#[derive(Serialize)]
pub(super) struct WriteData<'a> {
    pub projection: &'a PandocProjection,
    pub generation: SafeInteger,
    pub versions: &'a Versions,
    pub diagnostics: &'a [Diagnostic],
    pub resources: &'a BTreeMap<String, String>,
    pub reference: &'a Value,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub derivatives: &'a BTreeMap<u64, String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MathReply {
    pub supplements: Vec<MathSupplement>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WriteReply {
    pub document: String,
    pub files: BTreeMap<String, String>,
    pub receipt: Value,
    pub diagnostics: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
struct Reply<T> {
    version: u32,
    #[serde(default, deserialize_with = "present")]
    value: Option<T>,
    #[serde(default, deserialize_with = "present")]
    error: Option<Value>,
}
pub(super) fn parse<T: DeserializeOwned>(bytes: &[u8], success: bool) -> Result<T> {
    let r: Reply<T> = serde_json::from_slice(bytes)?;
    match (r.version, r.value, r.error, success) {
        (1, Some(value), None, true) => Ok(value),
        (1, None, Some(error), false) => {
            let d: Diagnostic = serde_json::from_value(error.clone())?;
            if serde_json::to_value(d)? != error {
                return Err("Invalid helper diagnostic".into());
            }
            Err(format!("Node helper: {error}").into())
        }
        _ => Err("Invalid helper response envelope or exit status".into()),
    }
}
fn valid_docx_report(report: &Value) -> bool {
    let nonempty = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    report.as_object().is_some_and(|fields| fields.len() == 2)
        && report["policy"] == "word-primary-names-v1"
        && report["styles"].as_array().is_some_and(|styles| {
            styles.iter().all(|style| {
                style.as_object().is_some_and(|fields| fields.len() == 4)
                    && matches!(style["family"].as_str(), Some("paragraph" | "character"))
                    && style["roles"]
                        .as_array()
                        .is_some_and(|roles| !roles.is_empty() && roles.iter().all(nonempty))
                    && nonempty(&style["name"])
                    && nonempty(&style["styleId"])
            })
        })
}

fn valid_derived_locations(item: &Value, format: &str) -> bool {
    let Some(locations) = item["locations"].as_array() else {
        return false;
    };
    if let [only] = locations.as_slice() {
        return only.as_str().is_some_and(|path| !path.is_empty())
            && item["location"] == *only
            && (format != "markdown" || item["filename"] == *only);
    }
    let mut paths = BTreeSet::new();
    locations.len() > 1
        && format != "markdown"
        && item["location"].is_null()
        && locations.iter().all(|value| {
            value
                .as_str()
                .is_some_and(|path| !path.is_empty() && paths.insert(path))
        })
}

// The native core supplies the authoritative receipt, capabilities and media
// descriptors. Compare against them directly instead of maintaining a second
// schema for native projection semantics.
pub(super) fn check_receipt(
    projection: &PandocProjection,
    versions: &Versions,
    receipt: &Value,
    budget: &Value,
    reference: &Value,
    format: &str,
) -> Result<()> {
    let native = serde_json::to_value(&projection.receipt)?;
    let base = native
        .as_object()
        .ok_or("Native receipt must be an object")?;
    let actual = receipt.as_object().ok_or("Invalid writer receipt")?;
    let extensions = [
        "runtime",
        "media",
        "artifact",
        "writerStderr",
        "options",
        "capabilities",
    ];
    if actual.len() != base.len() + extensions.len()
        || !base.iter().all(|(k, v)| actual.get(k) == Some(v))
        || !extensions.iter().all(|k| actual.contains_key(*k))
    {
        return Err("Invalid native writer receipt fields".into());
    }
    let policies: Value =
        serde_json::from_str(include_str!("../../../../../src/pandoc/writer-policy.json"))?;
    let mut ast_budget = budget.clone();
    ast_budget
        .as_object_mut()
        .ok_or("Invalid native budget")?
        .remove("maxRssBytes");
    let options = receipt["options"]
        .as_object()
        .ok_or("Invalid writer provenance")?;
    let common = [
        ("budget", &ast_budget),
        ("writer", &policies[format]),
        ("reference", reference),
    ];
    let docx = format == "docx";
    if receipt["runtime"] != serde_json::json!({"pandoc":"3.9","engine":versions})
        || options.len() != common.len() + usize::from(docx)
        || !common
            .iter()
            .all(|(key, value)| options.get(*key) == Some(*value))
        || (docx && !valid_docx_report(&receipt["options"]["docx"]))
        || receipt["capabilities"] != serde_json::to_value(&projection.capabilities)?
        || !receipt["writerStderr"].is_string()
        || receipt["artifact"].as_object().is_none_or(|m| {
            m.len() != 2 || !m.contains_key("sha256") || !m.contains_key("byteLength")
        })
    {
        return Err("Invalid writer provenance".into());
    }
    let media = receipt["media"].as_array().ok_or("Invalid media receipt")?;
    if media.len() != projection.resources.len() {
        return Err("Invalid media receipt count".into());
    }
    for (item, resource) in media.iter().zip(&projection.resources) {
        if resource.bytes.is_some() {
            return Err("Release native media buffers before receipt verification".into());
        }
        let mut description = serde_json::to_value(resource)?;
        let base = description
            .as_object_mut()
            .ok_or("Invalid media description")?;
        base.remove("bytes");
        let extra = [
            "originalPath",
            "filename",
            "byteLength",
            "location",
            "locations",
            "disposition",
        ];
        let actual = item.as_object().ok_or("Invalid media receipt entry")?;
        let disposition = if resource.placeholder.is_some() {
            "placeholder"
        } else if format == "markdown" {
            "linked"
        } else {
            "embedded"
        };
        if actual.len() != base.len() + extra.len()
            || !base.iter().all(|(k, v)| actual.get(k) == Some(v))
            || !extra.iter().all(|k| actual.contains_key(*k))
            || item["originalPath"]
                != serde_json::to_value(
                    resource
                        .original_reference
                        .as_ref()
                        .or(resource.path.as_ref()),
                )?
            || item["byteLength"].as_u64().is_none()
            || resource.derivation.as_ref().is_some_and(|d| {
                item["byteLength"] != d.output_byte_length.get()
                    || item["filename"]
                        != format!("r-derivative.{}.{}.png", d.index.get(), d.source_sha256)
                    || !valid_derived_locations(item, format)
            })
            || item["disposition"] != disposition
            || !(item["location"].is_null() || item["location"].is_string())
            || !(item["filename"].is_null() || item["filename"].is_string())
            || item["locations"]
                .as_array()
                .is_none_or(|a| !a.iter().all(Value::is_string))
        {
            return Err("Invalid writer media provenance".into());
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Serialize, ser::SerializeSeq};
    use std::cell::Cell;
    #[test]
    fn repeated_office_payloads_can_occupy_distinct_package_locations() {
        let item = serde_json::json!({
            "filename": "r-plate.png", "location": null, "locations": ["Pictures/1.png", "Pictures/2.png"]
        });
        assert!(valid_derived_locations(&item, "odt"));
        assert!(!valid_derived_locations(&item, "markdown"));
    }

    #[test]
    fn accepts_docx_style_report_only_with_closed_writer_provenance() {
        use idmlflow_core::{ListAnalysis, ProjectionReceipt};
        use serde_json::json;

        let handle = json!({"session": 1, "slot": 1});
        let projection = PandocProjection {
            ast: Value::Null,
            resources: vec![],
            capabilities: vec![],
            receipt: ProjectionReceipt {
                preparation: serde_json::from_value(handle.clone()).unwrap(),
                source_hash: "source".into(),
                model_hash: "model".into(),
                profile_hash: "profile".into(),
                list_analysis: ListAnalysis {
                    mapped: serde_json::from_value(handle).unwrap(),
                    method: "fixture",
                    lists: vec![],
                    markers: vec![],
                    omitted_numbers: serde_json::from_value(json!(0)).unwrap(),
                    neutralized_bullets: serde_json::from_value(json!(0)).unwrap(),
                },
                math_field_rules: BTreeMap::new(),
                index_placements: vec![],
                events: vec![],
                paragraphs: vec![],
                math: vec![],
                target: Default::default(),
            },
        };
        let versions = Versions::default();
        let budget = json!({"maxInputBytes": 1024, "maxRssBytes": 8192});
        let reference = json!({"sha256": "template", "originalPath": "Press.docx"});
        let policies: Value =
            serde_json::from_str(include_str!("../../../../../src/pandoc/writer-policy.json"))
                .unwrap();
        let mut receipt = serde_json::to_value(&projection.receipt).unwrap();
        receipt["runtime"] = json!({"pandoc": "3.9", "engine": versions});
        receipt["media"] = json!([]);
        receipt["artifact"] = json!({"sha256": "artifact", "byteLength": 17});
        receipt["writerStderr"] = json!("");
        receipt["capabilities"] = json!([]);
        let common_options = json!({"budget": {"maxInputBytes": 1024}, "reference": reference});
        receipt["options"] = common_options.clone();
        receipt["options"]["writer"] = policies["docx"].clone();
        let report = json!({"policy": "word-primary-names-v1", "styles": [{
            "family": "paragraph", "roles": ["epigraph"], "name": "Epigraph", "styleId": "PressQuote"
        }]});
        receipt["options"]["docx"] = report.clone();
        let check = |candidate: &Value, format| {
            check_receipt(
                &projection,
                &versions,
                candidate,
                &budget,
                &reference,
                format,
            )
        };
        check(&receipt, "docx").unwrap();
        let mut no_styles = receipt.clone();
        no_styles["options"]["docx"]["styles"] = json!([]);
        check(&no_styles, "docx").unwrap();
        for (path, value) in [
            ("/options/docx", Value::Null),
            ("/options/docx/policy", json!("unknown")),
            ("/options/docx/styles/0", json!({"family":"paragraph"})),
            ("/options/docx/styles/0/family", json!("table")),
            ("/options/docx/styles/0/roles", json!([])),
            ("/options/docx/styles/0/roles/0", json!(1)),
            ("/options/docx/styles/0/name", json!(42)),
            ("/options/docx/styles/0/styleId", json!("")),
            ("/options/reference/sha256", json!("another template")),
            ("/options/budget/maxInputBytes", json!(2048)),
            ("/options/writer", json!({})),
        ] {
            let mut changed = receipt.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(check(&changed, "docx").is_err(), "{path}");
        }
        let mut unknown = receipt.clone();
        unknown["options"]["docx"]["styles"][0]["extra"] = json!(true);
        assert!(check(&unknown, "docx").is_err());
        unknown["options"]["other"] = json!(true);
        assert!(check(&unknown, "docx").is_err());
        receipt["options"]["docx"]["extra"] = json!(true);
        assert!(check(&receipt, "docx").is_err());
        receipt["options"] = common_options;
        receipt["options"]["writer"] = policies["markdown"].clone();
        check(&receipt, "markdown").unwrap();
        receipt["options"]["docx"] = report;
        assert!(check(&receipt, "markdown").is_err());
    }
    #[test]
    fn request_stops_visiting_media_at_the_wire_budget() {
        struct Octets(Cell<usize>);
        impl Serialize for Octets {
            fn serialize<S: serde::Serializer>(
                &self,
                s: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                let mut seq = s.serialize_seq(Some(100_000))?;
                for _ in 0..100_000 {
                    self.0.set(self.0.get() + 1);
                    seq.serialize_element(&255u8)?
                }
                seq.end()
            }
        }
        let bytes = Octets(Cell::new(0));
        assert!(encode(Kind::Write, &serde_json::Value::Null, &bytes, 1024).is_err());
        assert!((1..256).contains(&bytes.0.get()));
    }
    #[test]
    fn envelopes_and_operations_are_closed() {
        let val = |s: &str| parse::<MathReply>(s.as_bytes(), true).is_ok();
        assert!(val(r#"{"version":1,"value":{"supplements":[]}}"#));
        for s in [
            r#"{"version":1,"extra":0,"value":{"supplements":[]}}"#,
            r#"{"version":1,"value":{"supplements":[],"extra":0}}"#,
            r#"{"version":1,"value":{"supplements":[]},"error":null}"#,
            r#"{"version":2,"value":{"supplements":[]}}"#,
            r#"{"version":1,"value":{"document":"a"}}"#,
            r#"{"version":1,"value":{}}"#,
        ] {
            assert!(!val(s), "{s}")
        }
        for s in [
            r#"{"version":1,"value":{"document":"AA==","files":{},"receipt":{},"diagnostics":[],"extra":0}}"#,
            r#"{"version":1,"value":{"document":[],"files":{},"receipt":{},"diagnostics":[]}}"#,
            r#"{"version":1,"value":{"document":"AA==","files":{"foo":42},"receipt":{},"diagnostics":[]}}"#,
        ] {
            assert!(parse::<WriteReply>(s.as_bytes(), true).is_err())
        }
        let diagnostic = serde_json::json!({"phase":"pandoc.worker","severity":"error","code":"worker_failed","message":"failed","part":null,"locator":null});
        let valid = serde_json::json!({"version":1,"error":diagnostic});
        let error = |reply: &Value| {
            parse::<MathReply>(&serde_json::to_vec(reply).unwrap(), false)
                .err()
                .unwrap()
                .to_string()
        };
        assert!(error(&valid).starts_with("Node helper:"));
        for key in ["part", "locator", "phase"] {
            let mut incomplete = valid.clone();
            incomplete["error"].as_object_mut().unwrap().remove(key);
            assert!(!error(&incomplete).starts_with("Node helper:"));
        }
        assert!(parse::<WriteReply>(br#"{"version":1,"value":{"supplements":[]}}"#, true).is_err());
        assert!(parse::<MathReply>(br#"{"version":1,"value":{"supplements":[]}}"#, false).is_err());
    }
}
