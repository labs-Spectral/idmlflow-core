use super::*;
use std::collections::BTreeSet;

#[derive(Default, Clone, Copy)]
struct Context<'a> {
    pstyle: Option<&'a str>,
    cstyle: Option<&'a str>,
    scope: Option<usize>,
    paragraph: Option<usize>,
    character: Option<usize>,
    content: bool,
    xml_element: Option<usize>,
}

pub(super) fn range(start: usize, end: usize) -> DecodedRange {
    DecodedRange {
        start: safe(start),
        end: safe(end),
        unit: OffsetUnit::UnicodeScalar,
    }
}

struct Paragraphs<'a> {
    placements: &'a [ResolvedNode],
    open: BTreeMap<usize, usize>,
    output: Vec<ResolvedParagraph>,
    /// Consolidate sibling ranges only under containers where Br was pulled up (X022).
    separated: BTreeSet<usize>,
}
impl Paragraphs<'_> {
    fn node(&self, position: usize) -> usize {
        self.placements[position].node.get() as usize
    }

    fn paragraph(&mut self, ctx: Context, at: usize, b: &mut Budget) -> Result<usize> {
        let scope = ctx.scope.expect("paragraph scope");
        let at_range = ctx.paragraph.expect("paragraph range");
        let psr = self.node(at_range);
        b.work(1)?;
        let open = self.open.get(&scope).copied();
        if let Some(index) = open
            && self.output[index]
                .constituents
                .last()
                .is_some_and(|c| c.placement == safe(at_range))
        {
            return Ok(index);
        }
        b.work(ctx.pstyle.map_or(0, str::len))?;
        let make_style = |b: &mut Budget| {
            ctx.pstyle
                .map(|s| key(StyleCategory::Paragraph, s, b))
                .transpose()
        };
        b.records(1)?;
        let member = ParagraphConstituent {
            placement: safe(at_range),
            source_node: safe(psr),
            style: make_style(b)?,
        };
        if let Some(index) = open
            && self.separated.contains(&ctx.xml_element.unwrap_or(scope))
        {
            self.output[index].constituents.push(member);
            return Ok(index);
        }
        let index = self.output.len();
        b.records(2)?;
        self.output.push(ResolvedParagraph {
            scope: safe(scope),
            paragraph_range: safe(psr),
            placement: safe(at),
            style: None,
            style_placement: None,
            constituents: vec![member],
            distinct_styles: safe(0),
            runs: vec![],
            math_tools_ranges: vec![],
            end_break: None,
        });
        self.open.insert(scope, index);
        Ok(index)
    }
    fn push(
        &mut self,
        ctx: Context,
        at: usize,
        kind: RunKind,
        value: &str,
        offsets: Option<DecodedRange>,
        b: &mut Budget,
    ) -> Result<()> {
        let p = self.paragraph(ctx, at, b)?;
        let csr = ctx.character.map(|c| self.node(c));
        let style = ctx.cstyle;
        b.records(1)?;
        let run = ResolvedRun {
            kind,
            text: b.string(value)?,
            source_node: safe(self.node(at)),
            placement: safe(at),
            paragraph_range: safe(self.node(ctx.paragraph.unwrap())),
            paragraph_placement: safe(ctx.paragraph.unwrap()),
            character_range: csr.map(safe),
            character_style: style
                .map(|s| key(StyleCategory::Character, s, b))
                .transpose()?,
            range: offsets,
            nested: None,
        };
        self.output[p].runs.push(run);
        Ok(())
    }
    fn end(
        &mut self,
        ctx: Context,
        at: usize,
        offset: Option<DecodedRange>,
        b: &mut Budget,
    ) -> Result<()> {
        let p = self.paragraph(ctx, at, b)?;
        self.output[p].end_break = Some(ParagraphBreak {
            placement: safe(at),
            range: offset,
        });
        self.open.remove(&ctx.scope.unwrap());
        Ok(())
    }
    fn text(&mut self, ctx: Context, at: usize, value: &str, b: &mut Budget) -> Result<()> {
        b.work(value.len())?;
        content_segments(value, |kind, text, range| match kind {
            Some(kind) => self.push(ctx, at, kind, text, Some(range), b),
            None => self.end(ctx, at, Some(range), b),
        })
    }
}

/// Decode native Content once for both style-range paragraphs and bare editorial scopes.
/// None marks a logical paragraph separator. All ranges are in source Unicode scalars.
pub(crate) fn content_segments(
    value: &str,
    mut emit: impl FnMut(Option<RunKind>, &str, DecodedRange) -> Result<()>,
) -> Result<()> {
    let (mut byte, mut start, mut length) = (0, 0, 0);
    for (i, (offset, ch)) in value.char_indices().enumerate() {
        length = i + 1;
        if !matches!(ch, '\t' | '\u{2029}') {
            continue;
        }
        if offset > byte {
            emit(Some(RunKind::Text), &value[byte..offset], range(start, i))?;
        }
        if ch == '\t' {
            emit(Some(RunKind::Tab), "\t", range(i, i + 1))?;
        } else {
            emit(None, "", range(i, i + 1))?;
        }
        byte = offset + ch.len_utf8();
        start = i + 1;
    }
    if byte < value.len() {
        emit(Some(RunKind::Text), &value[byte..], range(start, length))?;
    }
    Ok(())
}
/// ResultText is a single recorded attribute, including tabs, separators and an empty result.
pub(crate) fn recorded_variable(node: &XmlNode) -> Option<(&str, DecodedRange)> {
    let text = node.attribute(None, "ResultText")?;
    Some((text, literal_range(text)))
}
pub(crate) fn literal_range(value: &str) -> DecodedRange {
    range(0, value.chars().count())
}

/// Placed native objects which carry meaningful content independently of text.
pub(crate) fn anchored_object(name: &str) -> bool {
    matches!(
        name,
        "Footnote"
            | "Table"
            | "Group"
            | "TextFrame"
            | "Rectangle"
            | "Polygon"
            | "Oval"
            | "GraphicLine"
            | "Endnote"
            | "PageReference"
            | "ParagraphDestination"
            | "HyperlinkTextDestination"
    )
}
pub(super) fn key(category: StyleCategory, value: &str, b: &mut Budget) -> Result<StyleKey> {
    Ok(StyleKey {
        category,
        native_id: b.string(value)?,
    })
}

fn labelled_destination_break(t: &Tree, i: usize, b: &mut Budget) -> Result<bool> {
    let Some(parent) = t.nodes[i].parent else {
        return Ok(false);
    };
    let siblings = &t.nodes[parent].children;
    b.work(siblings.len())?;
    if siblings
        .iter()
        .copied()
        .take_while(|&c| c != i)
        .filter(|&c| t.nodes[c].xml.element_name().is_some())
        .last()
        .is_none_or(|c| t.name(c) != "Content")
    {
        return Ok(false);
    }
    for p in t.descendants(i, b)? {
        if t.name(p) == "KeyValuePair"
            && t.attr(p, "Key") == Some("px:Foot2EndnoteHyperlink")
            && t.nodes[p].parent.is_some_and(|l| {
                t.name(l) == "Label"
                    && t.nodes[l]
                        .parent
                        .is_some_and(|k| t.name(k) == "Properties" && t.nodes[k].parent == Some(i))
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
}
pub(super) fn resolve(
    t: &Tree,
    placements: &[ResolvedNode],
    missing_story_content: &BTreeSet<usize>,
    fields: &[ResolvedMathToolsField],
    b: &mut Budget,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<ResolvedParagraph>> {
    if !placements
        .iter()
        .any(|p| t.name(p.node.get() as usize) == "ParagraphStyleRange")
    {
        return Ok(Vec::new());
    }
    let mut contexts = Vec::<Context>::new();
    b.bytes(placements.len().saturating_mul(128))?;
    b.work(placements.len().saturating_mul(2))?;
    let mut result = Paragraphs {
        placements,
        open: BTreeMap::new(),
        output: vec![],
        separated: BTreeSet::new(),
    };
    for (at, p) in placements.iter().enumerate() {
        let i = p.node.get() as usize;
        let mut ctx = p
            .parent
            .map(|n| contexts[n.get() as usize])
            .unwrap_or_default();
        match t.name(i) {
            "EndnoteRange" => {
                // A native range can be inside a paragraph and character range.
                // Keep those source styles while starting an independent body.
                ctx.scope = Some(at);
                ctx.xml_element = None;
                ctx.content = false;
            }
            "Cell" | "Footnote" | "Story" | "XmlStory" | "TextFrame" | "Table" | "Group" => {
                ctx = Context {
                    scope: Some(at),
                    ..Context::default()
                };
            }
            "ParagraphStyleRange" => {
                ctx.pstyle = t.attr(i, "AppliedParagraphStyle");
                ctx.cstyle = None;
                ctx.paragraph = Some(at);
                ctx.character = None;
                ctx.content = false;
            }
            "CharacterStyleRange" => {
                ctx.character = Some(at);
                ctx.cstyle = t.attr(i, "AppliedCharacterStyle");
                if !missing_story_content.is_empty() {
                    let children = &t.nodes[i].children;
                    b.work(children.len())?;
                    let elements = children
                        .iter()
                        .filter(|&&c| t.nodes[c].xml.element_name().is_some());
                    if elements.clone().any(|c| missing_story_content.contains(c))
                        && elements.clone().all(|c| missing_story_content.contains(c))
                    {
                        ctx.paragraph = None;
                    }
                }
            }
            "Properties" => {
                ctx.paragraph = None;
                ctx.character = None;
                ctx.content = false;
            }
            "Content" => ctx.content = true,
            "XMLElement" => ctx.xml_element = Some(at),
            "Br" if ctx.paragraph.is_some() && ctx.scope.is_some() => {
                b.indexes(1)?;
                result
                    .separated
                    .insert(ctx.xml_element.or(ctx.scope).unwrap());
            }
            _ => (),
        }
        contexts.push(ctx);
    }
    let mut pending = fields.iter().enumerate().peekable();
    // An exit of the final range can follow the last placed node.
    for at in 0..=placements.len() {
        while let Some(&(index, field)) = pending.peek()
            && field.insertion_boundary == safe(at)
        {
            pending.next();
            let owner = field.owner_placement.get() as usize;
            let ctx = contexts[owner];
            if let Some(member) = ctx.paragraph
                && ctx.scope.is_some()
            {
                // The boundary is an inter-node slot. Keep an actual source placement
                // as the paragraph's provenance, even if the slot is past the final node.
                let p = result.paragraph(ctx, field.field_placement.get() as usize, b)?;
                b.records(1)?;
                result.output[p]
                    .math_tools_ranges
                    .push(ParagraphMathToolsRange {
                        field: safe(index),
                        character_placement: ctx.character.map(safe),
                        paragraph_placement: safe(member),
                    });
            }
        }
        let Some(&ctx) = contexts.get(at) else { break };
        let i = result.node(at);
        // Retain the anchored object in its host paragraph and restart paragraph scope inside it.
        let anchored = anchored_object(t.name(i))
            || (t.name(i) == "XMLElement" && {
                b.work(t.nodes[i].children.len())?;
                t.nodes[i].children.iter().all(|&n| {
                    t.name(n) == "XMLAttribute" || t.nodes[n].xml.element_name().is_none()
                })
            });
        if anchored && let Some(parent) = placements[at].parent {
            let host = contexts[parent.get() as usize];
            if host.paragraph.is_some() && host.scope.is_some() {
                if t.name(i) == "ParagraphDestination" && labelled_destination_break(t, i, b)? {
                    result.end(host, at, None, b)?;
                }
                result.push(host, at, RunKind::Object, "", None, b)?;
            }
        }
        if ctx.paragraph.is_none() || ctx.scope.is_none() {
            continue;
        }
        match &t.nodes[i].xml.kind {
            XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } if ctx.content => {
                result.text(ctx, at, value, b)?
            }
            XmlNodeKind::ProcessingInstruction { target, data } if ctx.content => {
                let kind = match (target.as_str(), data.as_deref()) {
                    ("ACE", Some("3")) => RunKind::EndNestedStyle,
                    ("ACE", Some("4")) => RunKind::FootnoteMarker,
                    ("ACE", Some("7")) => RunKind::IndentToHere,
                    ("ACE", Some("8")) => RunKind::RightTab,
                    ("ACE", Some("18")) => RunKind::PageNumber,
                    ("xml-model", _) => continue,
                    _ => RunKind::ProcessingInstruction,
                };
                result.push(ctx, at, kind, "", None, b)?;
            }
            _ => match t.name(i) {
                "Br" => result.end(ctx, at, None, b)?,
                "TextVariableInstance" => {
                    if let Some((text, range)) = recorded_variable(t.nodes[i].xml) {
                        b.work(text.len())?;
                        result.push(ctx, at, RunKind::VariableResult, text, Some(range), b)?;
                    }
                }
                _ => (),
            },
        }
    }
    nested::apply(t, &mut result.output, b, diagnostics)?;
    Ok(result.output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charges_new_range_spelling_once_for_many_runs() {
        let native = "ParagraphStyle/".to_string() + &"x".repeat(8192);
        let placements: Vec<_> = (0..3)
            .map(|i| ResolvedNode {
                node: safe(i),
                parent: None,
            })
            .collect();
        let mut paragraphs = Paragraphs {
            placements: &placements,
            open: BTreeMap::new(),
            output: vec![],
            separated: BTreeSet::from([0]),
        };
        let mut b = Budget {
            storage: 100_000,
            work: (native.len() * 3 + 512) as u64,
        };
        let start = b.work;
        let ctx = Context {
            pstyle: Some(&native),
            scope: Some(0),
            ..Default::default()
        };
        for range in [1, 2] {
            paragraphs
                .paragraph(
                    Context {
                        paragraph: Some(range),
                        ..ctx
                    },
                    range,
                    &mut b,
                )
                .unwrap();
        }
        assert!(start - b.work >= (2 * native.len()) as u64);
        for _ in 0..256 {
            assert_eq!(
                paragraphs
                    .paragraph(
                        Context {
                            paragraph: Some(2),
                            ..ctx
                        },
                        2,
                        &mut b
                    )
                    .unwrap(),
                0
            );
        }
        assert_eq!(paragraphs.output[0].constituents.len(), 2);
    }
}
