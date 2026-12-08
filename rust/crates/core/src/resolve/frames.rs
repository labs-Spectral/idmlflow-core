use super::*;
pub(super) fn index(
    t: &Tree,
    b: &mut Budget,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<ResolvedFrame>> {
    let mut frames = vec![];
    for i in 0..t.nodes.len() {
        if !matches!(t.name(i), "TextFrame" | "EndnoteTextFrame") {
            continue;
        }
        let frame = |key: &str| {
            t.unique("TextFrame", t.attr(i, key))
                .or_else(|| t.unique("EndnoteTextFrame", t.attr(i, key)))
                .map(safe)
        };
        let f = ResolvedFrame {
            node: safe(i),
            story: t.unique("Story", t.attr(i, "ParentStory")).map(safe),
            previous: frame("PreviousTextFrame"),
            next: frame("NextTextFrame"),
            layer: t.unique("Layer", t.attr(i, "ItemLayer")).map(safe),
        };
        for (key, resolved) in [
            ("ParentStory", f.story),
            ("PreviousTextFrame", f.previous),
            ("NextTextFrame", f.next),
            ("ItemLayer", f.layer),
        ] {
            if t.attr(i, key).is_some_and(|s| s != "n") && resolved.is_none() {
                t.warning(i, "unresolved_frame_reference", key, b, diagnostics)?;
            }
        }
        b.records(1)?;
        frames.push(f);
    }
    Ok(frames)
}
