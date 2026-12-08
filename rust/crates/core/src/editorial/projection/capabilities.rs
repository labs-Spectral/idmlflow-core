use super::*;
use serde_json::Value;

/// Describe the native representation offered to each writer. Actual output qualification belongs
/// to the versioned provider. A raw block can be representable for one output only.
pub(super) fn raw_compatible(target: ProjectionFormat, format: &str) -> bool {
    match target {
        ProjectionFormat::Ast => true,
        ProjectionFormat::Markdown => matches!(format, "markdown" | "html"),
        ProjectionFormat::Docx => format == "openxml",
        ProjectionFormat::Odt => format == "opendocument",
        ProjectionFormat::Epub => matches!(format, "html" | "html5" | "epub"),
    }
}
pub(super) fn collect(
    ast: &Value,
    s: &Prepared,
    m: &MappedDocument,
    e: &EditorialDocument,
    index_placements: usize,
    left: &mut u64,
) -> Result<Vec<ProjectionCapability>> {
    use ProjectionRepresentation::*;
    let mut counts = BTreeMap::new();
    let mut raw = BTreeMap::<&str, BTreeSet<&str>>::new();
    let mut stack = vec![ast];
    while let Some(v) = stack.pop() {
        match v {
            Value::Array(a) => {
                spend(left, a.len() * 8)?;
                stack.extend(a.iter());
            }
            Value::Object(o) => {
                if let Some(t) = o.get("t").and_then(Value::as_str) {
                    *counts.entry(t).or_insert(0) += 1;
                    if matches!(t, "RawBlock" | "RawInline") {
                        if let Some(f) = v["c"][0].as_str() {
                            raw.entry(t).or_default().insert(f);
                        }
                    }
                }
                spend(left, o.len() * 8)?;
                stack.extend(o.values());
            }
            _ => {}
        }
    }
    let placeholder = s
        .public
        .resources
        .iter()
        .filter(|r| r.placeholder.is_some())
        .count();
    if placeholder > 0 {
        counts.insert("MediaPlaceholder", placeholder);
    }
    if index_placements > 0 {
        counts.insert("IndexPlacement", index_placements);
    }
    if let Some(&n) = counts.get("Note") {
        counts.insert("NativeNoteKind", n);
    }
    for event in e.events.iter().chain(&m.events) {
        *counts.entry(event.reason).or_default() += 1;
    }
    let events: BTreeSet<_> = e.events.iter().chain(&m.events).map(|v| v.reason).collect();
    let mut out = vec![];
    for (t, n) in counts {
        spend(left, 800 + t.len())?;
        let rep = if matches!(t, "NativeNoteKind" | "IndexPlacement") {
            MetadataRetained
        } else if events.contains(t) {
            if matches!(
                t,
                "indesign-thin-to-nnbsp-v1" | "removed-soft-hyphen" | "removed-feff"
            ) {
                QualifiedTransformation
            } else {
                NotProjected
            }
        } else if matches!(t, "MediaPlaceholder" | "Math") {
            QualifiedTransformation
        } else {
            Native
        };
        let mut outputs = BTreeMap::new();
        for (name, target) in [
            ("markdown", ProjectionFormat::Markdown),
            ("docx", ProjectionFormat::Docx),
            ("odt", ProjectionFormat::Odt),
            ("epub", ProjectionFormat::Epub),
        ] {
            let (representation, requirement) = if t == "IndexPlacement" {
                (
                    NotProjected,
                    "Index placement and native topic retained in the receipt",
                )
            } else if raw
                .get(t)
                .is_some_and(|formats| formats.iter().any(|f| !raw_compatible(target, f)))
            {
                (
                    NotProjected,
                    "No matching raw format contract for this target",
                )
            } else {
                let policy = match t {
                    "RawBlock" | "RawInline" => "Declared adapter format and version",
                    "NativeNoteKind" => {
                        "Original footnote or endnote kind retained in source and receipt"
                    }
                    "Note" => "Writer note behavior requires qualification",
                    "MediaPlaceholder" => {
                        "Visible textual placeholder and original resource manifest"
                    }
                    "Image" => "Supply qualified bytes to the writer",
                    "Math" => "Qualified TeX supplement and writer math conversion",
                    "MetaMap" | "MetaBool" | "MetaInlines" | "MetaBlocks" | "MetaList"
                    | "MetaString" => "Standalone typed metadata",
                    "Div" | "Span"
                        if matches!(target, ProjectionFormat::Docx | ProjectionFormat::Odt) =>
                    {
                        "Explicit writer style association and reference document contract"
                    }
                    _ => "Writer qualification pending",
                };
                (rep, policy)
            };
            outputs.insert(
                name,
                ProjectionOutputCapability {
                    representation,
                    requirement,
                    writer_qualified: false,
                },
            );
        }
        out.push(ProjectionCapability {
            construction: t.into(),
            occurrences: safe(n),
            model: Native,
            ast: rep,
            outputs,
        });
    }
    Ok(out)
}
