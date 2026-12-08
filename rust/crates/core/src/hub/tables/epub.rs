use super::*;
use regex::Regex;
use std::sync::LazyLock;

// The audited A-z range includes the six ASCII characters between Z and a.
static NAMES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:[_\-A-z0-9]+\.(?:jpe?g|tiff?|pdf|eps|ai|png)\p{Zs}*)+$").unwrap()
});
static JOIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.(jpe?g|tiff?|pdf|eps|ai|png)([^ \t\n\r])").unwrap());

fn normalized(text: &str) -> String {
    text.split([' ', '\t', '\r', '\n'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
#[derive(Default)]
struct Text {
    value: String,
    // Half-open ranges in the joined text, in order of the selected text nodes.
    leaves: Vec<(std::ops::Range<usize>, SafeInteger, SafeInteger)>,
    seen: BTreeSet<usize>,
}

fn span_text(
    v: &View,
    i: usize,
    include_notes: bool,
    out: &mut Text,
    b: &mut Budget,
) -> Result<()> {
    let mut stack = vec![i];
    while let Some(c) = stack.pop() {
        let n = &v.tagged.nodes[c];
        if native_properties(n) {
            continue;
        }
        if !include_notes
            && n.name
                .as_ref()
                .is_some_and(|q| q.namespace.is_none() && q.local == "Note")
        {
            continue;
        }
        let start = out.value.len();
        if !include_notes && n.name.is_none() && out.seen.contains(&c) {
            continue;
        }
        if let Some(r) = n.run
            && n.name.is_none()
        {
            let s =
                &v.sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize].text;
            b.charge(s.len())?;
            out.value.push_str(s);
        }
        if n.run.is_none()
            && n.name.is_none()
            && let Some(src) = n.source_node
        {
            let kind = &v.source.xml[src.get() as usize].kind;
            if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = kind {
                b.charge(value.len().saturating_mul(2))?;
                if let Some(range) = n.note_text_range {
                    out.value.extend(
                        value
                            .chars()
                            .skip(range.start.get() as usize)
                            .take((range.end.get() - range.start.get()) as usize),
                    );
                } else {
                    out.value.push_str(value);
                }
            }
        }
        if !include_notes && out.value.len() > start {
            b.charge(96)?;
            out.seen.insert(c);
            out.leaves.push((
                start..out.value.len(),
                safe(c),
                n.source_node.expect("tagged text has physical source"),
            ));
        }
        b.charge(8 * v.children[c].len() + 1)?;
        stack.extend(v.children[c].iter().rev());
    }
    Ok(())
}
pub(super) fn apply(v: &View, root: usize, t: &mut CalsTable, b: &mut Budget) -> Result<()> {
    let alternative = |i| {
        v.generated(i, "genSpan")
            && v.props(i)
                .get("condition")
                .is_some_and(|c| c == "EpubAlternative")
    };
    let mut stack = vec![(root, false)];
    let mut combined = Text::default();
    let mut paragraphs = BTreeMap::<usize, Vec<SafeInteger>>::new();
    while let Some((i, in_note)) = stack.pop() {
        if native_properties(&v.tagged.nodes[i]) || (i != root && v.generated(i, "genTable")) {
            continue;
        }
        let n = &v.tagged.nodes[i];
        let in_note = in_note
            || n.name
                .as_ref()
                .is_some_and(|q| q.namespace.is_none() && q.local == "Note");
        if alternative(i) {
            b.charge(96)?;
            t.alternative_spans.push(safe(i));
            if !in_note {
                span_text(v, i, false, &mut combined, b)?;
            }
            if let Some(parent) = n.parent.map(|p| p.get() as usize)
                && v.generated(parent, "genPara")
            {
                paragraphs.entry(parent).or_default().push(safe(i));
            }
        }
        b.charge(24 * v.children[i].len() + 1)?;
        stack.extend(v.children[i].iter().rev().map(|&c| (c, in_note)));
    }
    // Span suppression has a different XPath scope. It matches a direct child of a
    // paragraph whose *entire* descendant conditional text matches, including notes.
    for (p, spans) in paragraphs {
        let mut text = Text::default();
        let mut stack = vec![p];
        while let Some(i) = stack.pop() {
            if native_properties(&v.tagged.nodes[i]) {
                continue;
            }
            if alternative(i) {
                span_text(v, i, true, &mut text, b)?;
            }
            b.charge(1 + 8 * v.children[i].len())?;
            stack.extend(v.children[i].iter().rev());
        }
        b.charge(text.value.len() + 8 * spans.len())?;
        if NAMES.is_match(&text.value) {
            t.suppressed_spans.extend(spans);
        }
    }
    b.charge(combined.value.len().saturating_mul(24))?;
    let normalized = normalized(&combined.value);
    t.has_alternative = NAMES.is_match(&normalized);
    if t.has_alternative {
        let split = JOIN.replace_all(&normalized, ".${1} ${2}");
        if NAMES.is_match(&split) {
            let mut cursor = 0;
            for s in split.split(' ').filter(|s| !s.is_empty()) {
                b.charge(96 + s.len())?;
                // XML whitespace normalization and the boundary replacement change
                // separators only. Locate each token once, proceeding through the input.
                let start = cursor
                    + combined.value[cursor..]
                        .find(s)
                        .ok_or_else(|| invalid("Missing EPUB filename source"))?;
                let end = start + s.len();
                let mut fragments = vec![];
                let first = combined
                    .leaves
                    .partition_point(|(range, _, _)| range.end <= start);
                for (range, tagged_text, source) in &combined.leaves[first..] {
                    if range.start >= end {
                        break;
                    }
                    b.charge(64)?;
                    fragments.push(FileRefFragment {
                        tagged_text: *tagged_text,
                        source: *source,
                        start_byte: safe(start.saturating_sub(range.start)),
                        end_byte: safe(range.end.min(end) - range.start),
                    });
                }
                t.alternative_files.push(CalsFileReference {
                    fileref: s.into(),
                    fragments,
                });
                cursor = end;
            }
        }
    }
    Ok(())
}
