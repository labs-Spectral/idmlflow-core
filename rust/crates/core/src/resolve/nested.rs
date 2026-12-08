//! Named instructions from the active NestedStyles create-separators/apply passes.
//! All matching uses logical paragraph text before prose or typography transformations.
use super::*;
use crate::styles::{Candidate, StyleIndex};
use regex::Regex;
use std::{collections::BTreeSet, sync::OnceLock};

struct Rule {
    node: usize,
    style: String,
    delimiter: String,
    literal: bool,
    inclusive: bool,
    repeat: u64,
}
fn node_text(t: &Tree, i: usize, b: &mut Budget) -> Result<String> {
    let mut s = String::new();
    for j in t.descendants(i, b)? {
        if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = &t.nodes[j].xml.kind {
            b.bytes(value.len())?;
            s.push_str(value);
        }
    }
    Ok(s)
}
fn children_text(t: &Tree, i: usize, name: &str, b: &mut Budget) -> Result<String> {
    b.work(t.nodes[i].children.len())?;
    t.child(i, name)
        .map(|n| node_text(t, n, b))
        .transpose()
        .map(Option::unwrap_or_default)
}
fn supported(s: &str) -> bool {
    matches!(
        s,
        "EnSpace"
            | "EmSpace"
            | "ForcedLineBreak"
            | "NonbreakingSpace"
            | "AnyWord"
            | "Tabs"
            | "Letters"
            | "EndNestedStyle"
            | "Dropcap"
    )
}
struct Catalog {
    sets: BTreeMap<usize, Vec<Rule>>,
    styles: StyleIndex,
}
impl Catalog {
    fn new(t: &Tree, b: &mut Budget, d: &mut Vec<Diagnostic>) -> Result<Self> {
        let mut sets = BTreeMap::new();
        for &list in &t.nested_lists {
            let Some(owner) = t.nodes[list].parent.and_then(|p| t.nodes[p].parent) else {
                continue;
            };
            let mut rules = vec![];
            for &n in &t.nodes[list].children {
                if t.name(n) != "ListItem" || t.attr(n, "type") != Some("record") {
                    continue;
                }
                let Some(delim) = t.child(n, "Delimiter") else {
                    continue;
                };
                let delimiter = node_text(t, delim, b)?;
                let literal = t.attr(delim, "type") == Some("string");
                if !literal && !supported(&delimiter) {
                    t.warning(
                        delim,
                        "unsupported_nested_delimiter",
                        "The pinned nested-style matcher has no separator for this enumeration",
                        b,
                        d,
                    )?;
                }
                let repeat = children_text(t, n, "Repetition", b)?;
                b.records(1)?;
                rules.push(Rule {
                    node: n,
                    style: children_text(t, n, "AppliedCharacterStyle", b)?,
                    delimiter,
                    literal,
                    inclusive: children_text(t, n, "Inclusive", b)? == "true",
                    repeat: repeat
                        .parse::<i64>()
                        .map_or(1, |v| u64::try_from(v).unwrap_or(0)),
                });
            }
            b.records(1)?;
            sets.insert(owner, rules);
        }
        let mut styles = StyleIndex::default();
        for category in [StyleCategory::Paragraph, StyleCategory::Character] {
            let name = if category == StyleCategory::Paragraph {
                "ParagraphStyle"
            } else {
                "CharacterStyle"
            };
            for (&(_, id), indexes) in t
                .ids
                .range((name, "")..)
                .take_while(|((kind, _), _)| *kind == name)
            {
                for &i in indexes {
                    let mut owner = t.nodes[i].parent;
                    while let Some(p) = owner {
                        b.work(1)?;
                        if !matches!(
                            t.name(p),
                            "RootParagraphStyleGroup"
                                | "ParagraphStyleGroup"
                                | "RootCharacterStyleGroup"
                                | "CharacterStyleGroup"
                        ) {
                            break;
                        }
                        owner = t.nodes[p].parent;
                    }
                    if !owner.is_some_and(|p| {
                        t.nodes[p].xml.element_name().is_some_and(|n| {
                            n.namespace.as_deref() == Some(PACKAGING) && n.local == "Styles"
                        })
                    }) {
                        continue;
                    }
                    let display = t.attr(i, "Name").unwrap_or("");
                    b.records(3)?;
                    b.bytes(id.len().saturating_mul(3).saturating_add(display.len()))?;
                    styles.register(category, id, display, i);
                }
            }
        }
        Ok(Self { sets, styles })
    }
    fn lookup(
        &self,
        cat: StyleCategory,
        by_name: bool,
        s: &str,
        b: &mut Budget,
    ) -> Result<Option<usize>> {
        b.work(s.len())?;
        b.bytes(s.len())?;
        Ok(match self.styles.resolve(cat, by_name, s) {
            Some(Candidate::Unique(i)) => Some(i),
            _ => None,
        })
    }
    fn resolve_key(&self, t: &Tree, key: &mut StyleKey, b: &mut Budget) -> Result<()> {
        if let Some(id) = self
            .lookup(key.category, false, &key.native_id, b)?
            .and_then(|i| t.attr(i, "Self"))
            && id != key.native_id
        {
            key.native_id = b.string(id)?;
        }
        Ok(())
    }
    fn cascade(
        &self,
        t: &Tree,
        psr: usize,
        style: Option<&StyleKey>,
        b: &mut Budget,
    ) -> Result<(Option<usize>, usize, Option<SafeInteger>)> {
        let mut owner = self.sets.contains_key(&psr).then_some(psr);
        let local = owner.is_some();
        let mut next = if let Some(s) = style {
            self.lookup(StyleCategory::Paragraph, false, &s.native_id, b)?
        } else {
            None
        };
        if next.is_some_and(|n| t.attr(n, "EmptyNestedStyles") == Some("true")) && !local {
            return Ok((None, 0, None));
        }
        let mut visited = BTreeSet::new();
        let mut char_owner = None;
        let mut chars = None;
        let mut lines = None;
        while let Some(n) = next {
            b.indexes(1)?;
            b.work(t.nodes[n].xml.attributes().len().saturating_mul(5))?;
            if !visited.insert(n) {
                return Err(EngineError::new(
                    "style_inheritance_cycle",
                    "resolve",
                    "Cycle in named nested style cascade",
                )
                .in_part(t.nodes[n].part));
            }
            // key(...)[ListItem][last()] selects in document order, including a
            // base serialized after its child. Local Properties bypass that key.
            if !local
                && owner.is_none_or(|k| n > k)
                && self.sets.get(&n).is_some_and(|r| !r.is_empty())
            {
                owner = Some(n);
            }
            if let Some(value) = t.attr(n, "DropCapCharacters")
                && char_owner.is_none_or(|k| n > k)
            {
                chars = Some(value);
                char_owner = Some(n);
            }
            lines = lines.or(t.attr(n, "DropCapLines"));
            b.work(t.nodes[n].children.len())?;
            let property = t
                .child(n, "Properties")
                .map(|p| {
                    b.work(t.nodes[p].children.len())?;
                    Ok(t.child(p, "BasedOn"))
                })
                .transpose()?
                .flatten();
            let (val, by_name) = if let Some(base) = property {
                (
                    node_text(t, base, b)?,
                    t.attr(base, "type") == Some("string"),
                )
            } else if let Some(base) = t.attr(n, "BasedOn") {
                (b.string(base)?, false)
            } else {
                break;
            };
            if Some(val.as_str()) == t.attr(n, "Self") {
                break;
            }
            next = self.lookup(StyleCategory::Paragraph, by_name, &val, b)?;
        }
        let chars = chars
            .or_else(|| t.text_default.and_then(|i| t.attr(i, "DropCapCharacters")))
            .unwrap_or("");
        b.work(chars.len())?;
        let chars = chars
            .parse::<u64>()
            .ok()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0);
        let lines = lines
            .or_else(|| t.text_default.and_then(|i| t.attr(i, "DropCapLines")))
            .and_then(|v| v.parse::<u64>().ok())
            .and_then(|n| n.max(1).try_into().ok());
        Ok((owner, chars, lines))
    }
}
fn word_separator(c: char) -> bool {
    matches!(c, '\t' | ' ' | '\u{2001}'..='\u{2009}')
}
fn letter(c: char) -> bool {
    static LETTER: OnceLock<Regex> = OnceLock::new();
    LETTER
        .get_or_init(|| Regex::new(r"^\p{L}$").unwrap())
        .is_match(c.encode_utf8(&mut [0; 4]))
}
impl Rule {
    fn end(&self, chars: &[char], cap: usize, b: &mut Budget) -> Result<Option<usize>> {
        if self.repeat == 0 {
            return Ok(None);
        }
        if self.delimiter == "Dropcap" {
            if cap == 0 || cap > chars.len() {
                return Ok(None);
            }
            b.work(cap)?;
            return Ok(chars[..cap]
                .iter()
                .all(|c| !matches!(c, ' ' | '\t' | '\n' | '\r'))
                .then_some(if self.inclusive { cap } else { 0 }));
        }
        let mut i = 0;
        let mut found = 0;
        let mut last = None;
        while i < chars.len() {
            b.work(1)?;
            let start = i;
            let c = chars[i];
            i += 1;
            let matched = match self.delimiter.as_str() {
                "AnyWord" if !word_separator(c) => {
                    while i < chars.len() && !word_separator(chars[i]) {
                        b.work(1)?;
                        i += 1;
                    }
                    true
                }
                "AnyWord" => false,
                "EnSpace" => c == '\u{2002}',
                "EmSpace" => c == '\u{2003}',
                "ForcedLineBreak" => c == '\u{2028}',
                "NonbreakingSpace" => matches!(c, '\u{a0}' | '\u{202f}'),
                "^y" if self.literal => c == '\u{ea68}',
                _ if self.literal => {
                    b.work(self.delimiter.len())?;
                    self.delimiter.contains(c)
                }
                "Tabs" => c == '\t',
                "Letters" => letter(c),
                "EndNestedStyle" => c == '\u{ea63}',
                _ => false,
            };
            if matched {
                let end = if self.inclusive { i } else { start };
                last = if self.delimiter == "AnyWord" && end == chars.len() {
                    None
                } else {
                    Some(end)
                };
                found += 1;
                if found == self.repeat {
                    break;
                }
            }
        }
        Ok(last)
    }
}
fn match_text(run: &ResolvedRun) -> &str {
    match run.kind {
        RunKind::EndNestedStyle => "\u{ea63}",
        RunKind::IndentToHere => "\u{ea67}",
        RunKind::RightTab => "\u{ea68}",
        RunKind::FootnoteMarker => "Fn",
        _ => &run.text,
    }
}
struct Span<'a> {
    end: usize,
    rule: &'a Rule,
    style: &'a str,
    lines: Option<SafeInteger>,
}
fn fragment(
    run: &ResolvedRun,
    text: &str,
    from: usize,
    to: usize,
    span: Option<&Span>,
    b: &mut Budget,
) -> Result<ResolvedRun> {
    b.records(1)?;
    Ok(ResolvedRun {
        kind: run.kind,
        text: b.string(text)?,
        source_node: run.source_node,
        placement: run.placement,
        paragraph_range: run.paragraph_range,
        paragraph_placement: run.paragraph_placement,
        character_range: run.character_range,
        character_style: run
            .character_style
            .as_ref()
            .map(|s| paragraphs::key(s.category, &s.native_id, b))
            .transpose()?,
        range: run
            .range
            .map(|r| paragraphs::range(r.start.get() as usize + from, r.start.get() as usize + to)),
        nested: span
            .map(|s| {
                Ok(NestedApplication {
                    style: paragraphs::key(StyleCategory::Character, s.style, b)?,
                    instruction_node: safe(s.rule.node),
                    drop_cap_lines: s.lines,
                })
            })
            .transpose()?,
    })
}
pub(super) fn apply(
    t: &Tree,
    paragraphs: &mut [ResolvedParagraph],
    b: &mut Budget,
    d: &mut Vec<Diagnostic>,
) -> Result<()> {
    if paragraphs.is_empty() {
        return Ok(());
    }
    let catalog = Catalog::new(t, b, d)?;
    for p in paragraphs {
        for run in &mut p.runs {
            if let Some(key) = &mut run.character_style {
                catalog.resolve_key(t, key, b)?;
            }
        }
        let mut distinct = BTreeSet::new();
        let members = p.constituents.len();
        for member in &mut p.constituents {
            if let Some(key) = &mut member.style {
                catalog.resolve_key(t, key, b)?;
                b.indexes(1)?;
                b.work(
                    key.native_id
                        .len()
                        .saturating_mul(members.max(1).ilog2() as usize + 1),
                )?;
                distinct.insert(key.native_id.as_str());
            }
        }
        p.distinct_styles = safe(distinct.len());
        let mut single_range = p.paragraph_range;
        if distinct.len() == 1 {
            b.work(members)?;
            if let Some((member, key)) = p
                .constituents
                .iter()
                .find_map(|m| m.style.as_ref().map(|k| (m, k)))
            {
                p.style = Some(paragraphs::key(
                    StyleCategory::Paragraph,
                    &key.native_id,
                    b,
                )?);
                p.style_placement = Some(member.placement);
                single_range = member.source_node;
            }
        }
        if catalog.sets.is_empty() {
            continue;
        }
        let runs = std::mem::take(&mut p.runs);
        if p.distinct_styles.get() <= 1 {
            apply_range(
                t,
                &catalog,
                single_range,
                p.style.as_ref(),
                runs,
                &mut p.runs,
                b,
            )?;
        } else {
            let mut runs = runs.into_iter().peekable();
            for member in &p.constituents {
                let mut group = Vec::new();
                while runs
                    .peek()
                    .is_some_and(|r| r.paragraph_placement == member.placement)
                {
                    b.indexes(1)?;
                    group.push(runs.next().unwrap());
                }
                apply_range(
                    t,
                    &catalog,
                    member.source_node,
                    member.style.as_ref(),
                    group,
                    &mut p.runs,
                    b,
                )?;
            }
            debug_assert!(runs.next().is_none());
        }
    }
    Ok(())
}
fn apply_range(
    t: &Tree,
    catalog: &Catalog,
    range: SafeInteger,
    style: Option<&StyleKey>,
    runs: Vec<ResolvedRun>,
    output: &mut Vec<ResolvedRun>,
    b: &mut Budget,
) -> Result<()> {
    let (owner, cap, lines) = catalog.cascade(t, range.get() as usize, style, b)?;
    let Some(rules) = owner.and_then(|i| catalog.sets.get(&i)) else {
        output.extend(runs);
        return Ok(());
    };
    let mut chars = vec![];
    for run in &runs {
        let text = match_text(run);
        b.work(text.len())?;
        b.bytes(text.len().saturating_mul(4))?;
        chars.extend(text.chars());
    }
    let mut spans = vec![];
    let mut pos = 0;
    for rule in rules {
        b.work(1)?;
        let Some(length) = rule.end(&chars[pos..], cap, b)? else {
            break;
        };
        pos += length;
        if length > 0 {
            let style = catalog
                .lookup(StyleCategory::Character, false, &rule.style, b)?
                .and_then(|i| t.attr(i, "Self"))
                .unwrap_or(&rule.style);
            b.records(1)?;
            spans.push(Span {
                end: pos,
                rule,
                style,
                lines: if rule.delimiter == "Dropcap" {
                    lines
                } else {
                    None
                },
            });
        }
    }
    if spans.is_empty() {
        output.extend(runs);
        return Ok(());
    }
    let mut at = 0;
    let mut s = 0;
    for run in runs {
        let text = match_text(&run);
        b.work(text.len())?;
        let len = text.chars().count();
        if len == 0 || s == spans.len() {
            output.push(run);
            at += len;
            continue;
        }
        let (mut start, mut byte) = (0, 0);
        for (n, (offset, c)) in text.char_indices().enumerate() {
            let end = n + 1;
            let span = spans.get(s);
            if span.is_some_and(|s| s.end == at + end) || end == len {
                // ACE markers have matching surrogates but remain a single native control.
                if !run.text.is_empty() || end == len {
                    let part = if run.text.is_empty() {
                        ""
                    } else {
                        &run.text[byte..offset + c.len_utf8()]
                    };
                    output.push(fragment(&run, part, start, end, span, b)?);
                }
                if span.is_some_and(|s| s.end == at + end) {
                    s += 1
                }
                start = end;
                byte = offset + c.len_utf8();
            }
        }
        at += len;
    }
    Ok(())
}
