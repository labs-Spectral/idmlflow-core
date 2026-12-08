//! In-memory expert exports from the adopted Hub's shared override catalog.
mod audit;
mod css;
mod ods;
mod template;

use crate::{artifact_writer::Output, *};
use serde::Serialize;
use serde_json::json;
use std::{cmp::Ordering, collections::BTreeSet, io};

pub(super) fn validate(hub: &HubDocument, request: &StyleExportRequest) -> Result<(), EngineError> {
    validate_options(request)?;
    audit::Mapping::new(&request.mapping, hub.limits.max_artifact_bytes.get())?;
    Ok(())
}

fn validate_options(request: &StyleExportRequest) -> Result<(), EngineError> {
    let invalid = |message| EngineError::new("invalid_options", "styles", message);
    if request.profile_version != 1
        || request.outputs.is_empty()
        || request.outputs.len() > 4
        || request.outputs.iter().collect::<BTreeSet<_>>().len() != request.outputs.len()
    {
        return Err(invalid(
            "Expected profile version 1 and distinct style outputs",
        ));
    }
    if !request.mapping.is_empty() && !request.outputs.contains(&StyleExportKind::CoverageReport) {
        return Err(invalid("Style mapping rules require a coverage report"));
    }
    Ok(())
}

pub(super) fn export(hub: &HubDocument, request: StyleExportRequest) -> EngineResult<ArtifactSet> {
    validate_options(&request)?;
    let mut remaining = hub.limits.max_artifact_bytes.get();
    let mapping = audit::Mapping::new(&request.mapping, remaining)?;
    let catalog = build_override_catalog(hub, request.override_policy)?;
    let mut artifacts = Vec::with_capacity(request.outputs.len());
    for output in &request.outputs {
        use StyleExportKind::*;
        let (kind, name, mime, bytes) = match output {
            Css => (
                ArtifactKind::Css,
                "styles.css",
                "text/css",
                css::export(&catalog, remaining)?,
            ),
            Ods => (
                ArtifactKind::Ods,
                "styles.ods",
                ods::MIME,
                ods::export(&catalog, &hub.limits, remaining)?,
            ),
            TemplateJson => (
                ArtifactKind::TemplateJson,
                "styles-template.json",
                "application/json",
                template::export(&catalog, remaining)?,
            ),
            CoverageReport => (
                ArtifactKind::CoverageReport,
                "styles-coverage.json",
                "application/json",
                audit::export(&catalog, &mapping, remaining)?,
            ),
        };
        crate::xml::charge(&mut remaining, bytes.len() as u64, "Style artifact set")?;
        artifacts.push(Artifact {
            kind,
            name: name.into(),
            media_type: mime.into(),
            bytes,
            source: None,
        });
    }
    let mut output = OperationOutput::new(ArtifactSet {
        artifacts,
        media_references: vec![],
        source_hash: hub.source_hash.clone(),
        effective_options: EffectiveOptions {
            entrypoint: "style-exports-v1".into(),
            values: [
                ("profileVersion".into(), json!(request.profile_version)),
                ("outputs".into(), json!(request.outputs)),
                ("overridePolicy".into(), json!(request.override_policy)),
            ]
            .into(),
        },
        diagnostics: hub.diagnostics.clone(),
    });
    output.diagnostics.clone_from(&hub.diagnostics);
    Ok(output)
}

fn serialize(value: &impl Serialize, remaining: u64) -> Result<Vec<u8>, EngineError> {
    let mut writer = Output::new(remaining);
    let result = serde_json::to_writer(&mut writer, value);
    writer.result(result)?;
    Ok(writer.finish())
}

fn named_styles<'a>(catalog: &'a OverrideCatalog, layout: &str) -> Vec<&'a CatalogStyle> {
    let mut styles: Vec<_> = catalog
        .styles
        .iter()
        .filter(|s| s.emitted_named_rule && s.layout_type == layout)
        .collect();
    styles.sort_by(|a, b| natural_cmp(&a.projected_role, &b.projected_role));
    styles
}

fn decimal_value(ch: char) -> Option<u32> {
    use regex_syntax::hir::{Class, ClassUnicode, HirKind};
    use std::sync::LazyLock;

    static DECIMALS: LazyLock<ClassUnicode> = LazyLock::new(|| {
        let expression = regex_syntax::parse(r"\p{Nd}").expect("Unicode decimal class");
        let HirKind::Class(Class::Unicode(ranges)) = expression.into_kind() else {
            unreachable!("Unicode decimal numbers must form a Unicode class");
        };
        ranges
    });

    if ch.is_ascii() {
        return ch.to_digit(10);
    }
    let ranges = DECIMALS.ranges();
    let index = ranges.partition_point(|range| range.end() < ch);
    let range = ranges.get(index).filter(|range| range.start() <= ch)?;
    // Unicode encodes each decimal set as 0–9, including adjacent sets
    // collapsed into a single range by the regular expression library.
    Some((ch as u32 - range.start() as u32) % 10)
}

/// Compare Unicode decimal runs by magnitude without parsing a bounded integer.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn next_run<'a>(s: &mut &'a str, digit: bool) -> &'a str {
        let end = s
            .find(|c: char| decimal_value(c).is_some() != digit)
            .unwrap_or(s.len());
        let (run, tail) = s.split_at(end);
        *s = tail;
        run
    }

    let mut left = a;
    let mut right = b;
    loop {
        let (Some(l), Some(r)) = (left.chars().next(), right.chars().next()) else {
            return left
                .is_empty()
                .cmp(&right.is_empty())
                .reverse()
                .then_with(|| a.cmp(b));
        };
        let result = match (decimal_value(l).is_some(), decimal_value(r).is_some()) {
            (true, true) => {
                let l = next_run(&mut left, true)
                    .chars()
                    .filter_map(decimal_value)
                    .skip_while(|d| *d == 0);
                let r = next_run(&mut right, true)
                    .chars()
                    .filter_map(decimal_value)
                    .skip_while(|d| *d == 0);
                l.clone()
                    .count()
                    .cmp(&r.clone().count())
                    .then_with(|| l.cmp(r))
            }
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => {
                let l = next_run(&mut left, false);
                let r = next_run(&mut right, false);
                l.chars()
                    .flat_map(char::to_lowercase)
                    .cmp(r.chars().flat_map(char::to_lowercase))
            }
        };
        if result != Ordering::Equal {
            return result;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_runs_sort_across_scripts_and_beyond_integer_width() {
        assert_eq!(natural_cmp("x٠𝟡", "x１0"), Ordering::Less);
        assert_eq!(natural_cmp("x٠𝟡b", "x９c"), Ordering::Less);
        let smaller = format!("body{}", "𝟫".repeat(40));
        let larger = format!("body١{}", "０".repeat(40));
        assert_eq!(natural_cmp(&smaller, &larger), Ordering::Less);
    }
}
