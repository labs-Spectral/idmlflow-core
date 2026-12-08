//! Numbering instructions survive mapping. Counters and group membership are separate:
//! a paragraph can advance its native counter without belonging to an output list.
use super::*;
use crate::styles::{Candidate, StyleIndex};

type Issue = &'static str;
type Properties = BTreeMap<String, String>;

fn property<'a>(p: &'a Properties, k: &str) -> Option<&'a str> {
    p.get(k).map(String::as_str)
}
fn charge(budget: &mut u64, bytes: u64) -> Result<()> {
    crate::xml::charge(budget, bytes, "Editorial list analysis construction")
}

impl EditorialParagraph {
    /// A proposal from the effective native instruction. The mapping rule remains editable.
    pub fn proposed_list_target(&self) -> Option<MappingTarget> {
        match property(&self.list_properties, "BulletsAndNumberingListType") {
            Some("NumberedList") => Some(MappingTarget::OrderedList),
            Some("BulletList") => Some(MappingTarget::BulletList),
            _ => None,
        }
    }
}

impl NumberStyle {
    fn parse(value: Option<&str>) -> std::result::Result<Self, Issue> {
        match value {
            Some("1" | "1, 2" | "1, 2, 3, 4...") => Ok(Self::Decimal),
            Some("A" | "A, B" | "A, B, C, D...") => Ok(Self::UpperAlpha),
            Some("a" | "a, b" | "a, b, c, d...") => Ok(Self::LowerAlpha),
            Some("I" | "I, II" | "I, II, III, IV...") => Ok(Self::UpperRoman),
            Some("i" | "i, ii" | "i, ii, iii, iv...") => Ok(Self::LowerRoman),
            _ => Err("unsupported-numbering-format"),
        }
    }
    fn glyph(self, value: SafeInteger) -> std::result::Result<String, Issue> {
        let css = match self {
            Self::Decimal => "decimal",
            Self::UpperAlpha => "upper-alpha",
            Self::LowerAlpha => "lower-alpha",
            Self::UpperRoman => "upper-roman",
            Self::LowerRoman => "lower-roman",
        };
        if matches!(self, Self::UpperRoman | Self::LowerRoman) && !(1..4000).contains(&value.get())
            || matches!(self, Self::UpperAlpha | Self::LowerAlpha)
                && !(1..=26).contains(&value.get())
        {
            return Err("unsupported-numbering-format");
        }
        Ok(crate::numbering::format_number(value.get(), css))
    }
}
fn delimiter(expression: &str) -> Option<NumberDelimiter> {
    let label = expression.strip_suffix("^t").unwrap_or(expression);
    match label {
        "^#." => Some(NumberDelimiter::Period),
        "^#)" => Some(NumberDelimiter::OneParen),
        "(^#)" => Some(NumberDelimiter::TwoParens),
        _ => None,
    }
}

fn family_scopes<'a>(
    native: &Native<'a>,
    budget: &mut u64,
) -> Result<BTreeMap<&'a str, NumberingScope>> {
    let mut result = BTreeMap::new();
    for i in 0..native.compound.nodes.len() {
        let node = safe(i);
        if native.name(node) == "NumberingList"
            && native
                .parent(node)
                .is_some_and(|p| native.name(p) == "Document")
            && let Some(id) = native.attr(node, "Self")
        {
            charge(budget, 96)?;
            result
                .entry(id)
                .and_modify(|s| *s = NumberingScope::default())
                .or_insert(NumberingScope {
                    across_stories: native
                        .attr(node, "ContinueNumbersAcrossStories")
                        .and_then(|s| s.parse().ok()),
                    across_documents: native
                        .attr(node, "ContinueNumbersAcrossDocuments")
                        .and_then(|s| s.parse().ok()),
                });
        }
    }
    Ok(result)
}
#[derive(Clone, Copy)]
struct Counter {
    value: std::result::Result<SafeInteger, Issue>,
    style: std::result::Result<NumberStyle, Issue>,
    occurrence: usize,
    definite_occurrence: bool,
}
type History = BTreeMap<u8, Counter>;
/// Counters survive a branch change for continuation. The active branch only
/// contains actual ancestors, and a bullet can enclose a child without supplying digits.
#[derive(Default)]
struct FamilyCounters {
    history: History,
    branch: Vec<Option<Counter>>,
}
impl FamilyCounters {
    fn enter(&mut self, level: u8, numbered: bool) {
        let parent_depth = usize::from(level - 1);
        self.branch.truncate(parent_depth);
        if self.branch.len() == parent_depth {
            let current = numbered.then(|| self.history[&level]);
            self.branch.push(current);
        }
    }
}
pub(super) fn level(p: &Properties) -> Option<u8> {
    property(p, "NumberingLevel")?
        .parse::<u8>()
        .ok()
        .filter(|v| (1..=9).contains(v))
}
fn invalidate(counters: &mut FamilyCounters, level: Option<u8>, occurrence: usize) {
    counters
        .branch
        .truncate(level.map_or(0, |v| usize::from(v - 1)));
    for candidate in 1..=9 {
        if level.is_none_or(|v| v == candidate) {
            counters.history.insert(
                candidate,
                Counter {
                    value: Err("unknown-numbering-continuation"),
                    style: Err("unsupported-numbering-format"),
                    occurrence,
                    definite_occurrence: false,
                },
            );
        }
    }
}
fn value_at_start(p: &Properties) -> std::result::Result<SafeInteger, Issue> {
    property(p, "NumberingStartAt")
        .and_then(|v| v.parse::<u64>().ok())
        .and_then(|v| SafeInteger::try_from(v).ok())
        .ok_or("unknown-numbering-start")
}
fn advance(
    p: &Properties,
    level: u8,
    history: &History,
    enclosed: bool,
    local: bool,
) -> std::result::Result<SafeInteger, Issue> {
    let previous = history.get(&level);
    match property(p, "NumberingContinue") {
        Some("false") => return value_at_start(p),
        None if p.contains_key("NumberingStartAt") => return value_at_start(p),
        Some("true") => (),
        _ => return Err("unknown-numbering-continuation"),
    }
    let Some(previous) = previous else {
        return if enclosed {
            value_at_start(p)
        } else {
            Err("unknown-numbering-continuation")
        };
    };
    if !local {
        return Err("unknown-numbering-continuation");
    }
    match property(p, "NumberingApplyRestartPolicy") {
        None | Some("false") => (),
        Some("true") if level == 1 => (),
        Some("true") => {
            let upper = history
                .range(..level)
                .filter(|(_, c)| c.occurrence > previous.occurrence);
            match property(p, "NumberingRestartPolicy") {
                Some("AnyPreviousLevel") => {
                    let mut uncertain = false;
                    for (_, counter) in upper {
                        if counter.definite_occurrence {
                            return value_at_start(p);
                        }
                        uncertain = true;
                    }
                    if uncertain {
                        return Err("unknown-numbering-continuation");
                    }
                }
                _ => return Err("unsupported-numbering-restart"),
            }
        }
        _ => return Err("unsupported-numbering-restart"),
    }
    previous
        .value?
        .get()
        .checked_add(1)
        .and_then(|n| SafeInteger::try_from(n).ok())
        .ok_or("unknown-numbering-continuation")
}
fn render_label(
    expression: &str,
    level: u8,
    current: &Counter,
    branch: &[Option<Counter>],
) -> std::result::Result<String, Issue> {
    let mut label = String::new();
    let mut chars = expression.chars();
    while let Some(c) = chars.next() {
        if c != '^' {
            label.push(c);
            continue;
        }
        let counter = match chars.next() {
            Some('#') => current,
            Some('t') => {
                label.push('\t');
                continue;
            }
            Some(n @ '1'..='9') if (n as u8 - b'0') < level => branch
                .get(usize::from(n as u8 - b'1'))
                .and_then(Option::as_ref)
                .ok_or("missing-numbering-level")?,
            Some('1'..='9') => return Err("missing-numbering-level"),
            _ => return Err("unsupported-numbering-expression"),
        };
        label.push_str(&counter.style?.glyph(counter.value?)?);
    }
    Ok(label)
}

struct MarkerStyles<'a> {
    names: StyleIndex,
    rules: BTreeMap<(&'a [String], &'a str), (SafeInteger, &'a MappingTarget)>,
}
impl<'a> MarkerStyles<'a> {
    fn new(e: &EditorialDocument, m: &'a MappedDocument, budget: &mut u64) -> Result<Self> {
        let mut names = StyleIndex::default();
        for (i, s) in e
            .styles
            .iter()
            .enumerate()
            .filter(|(_, s)| s.key.category == StyleCategory::Character)
        {
            charge(
                budget,
                (s.key.native_id.len() + s.name.len()) as u64 * 8 + 256,
            )?;
            names.register(StyleCategory::Character, &s.key.native_id, &s.name, i);
        }
        let mut rules = BTreeMap::new();
        for (i, r) in m
            .profile
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.source.category == StyleCategory::Character)
        {
            charge(budget, 96)?;
            rules.insert(
                (r.source.group_path.as_slice(), r.source.name.as_str()),
                (safe(i), &r.target),
            );
        }
        Ok(Self { names, rules })
    }
    fn rule(
        &self,
        p: &Properties,
        e: &EditorialDocument,
    ) -> std::result::Result<Option<SafeInteger>, Issue> {
        let Some(reference) = property(p, "NumberingCharacterStyle").filter(|s| {
            crate::styles::has_binding(s) && *s != "CharacterStyle/$ID/[No character style]"
        }) else {
            return Ok(None);
        };
        let Some(Candidate::Unique(i)) =
            self.names
                .resolve(StyleCategory::Character, false, reference)
        else {
            return Err("unmapped");
        };
        let style = &e.styles[i];
        match self
            .rules
            .get(&(style.group_path.as_slice(), style.name.as_str()))
        {
            Some((_, MappingTarget::Delete)) => Err("deleted-generated-number"),
            Some((index, _)) => Ok(Some(*index)),
            None => Err("unmapped"),
        }
    }
}

#[derive(Default)]
struct OpenLists {
    stack: Vec<usize>,
    last_logical: Option<SafeInteger>,
}
impl OpenLists {
    fn plain(
        &mut self,
        lists: &mut [SemanticList],
        mapped: SafeInteger,
        p: &EditorialParagraph,
        body: bool,
    ) {
        // Differently mapped constituents of one break-bounded native item can yield
        // several blocks. A fresh body paragraph never implicitly continues an item.
        if body
            && p.resolved_paragraph.is_some()
            && self.last_logical == p.resolved_paragraph
            && let Some(&tail) = self.stack.last()
        {
            lists[tail]
                .items
                .last_mut()
                .unwrap()
                .push(ListBlock::Paragraph(mapped));
        } else {
            self.stack.clear();
            self.last_logical = None;
        }
    }
    fn item(
        &mut self,
        lists: &mut Vec<SemanticList>,
        mut candidate: SemanticList,
        mapped: SafeInteger,
        restart: bool,
    ) -> std::result::Result<(), Issue> {
        let depth = usize::from(candidate.level);
        if depth > self.stack.len() + 1 {
            return Err("invalid-list-level");
        }
        if depth > 1 {
            let parent = &lists[self.stack[depth - 2]];
            if candidate.family.is_none() || candidate.family != parent.family {
                return Err("invalid-list-level");
            }
        }
        self.stack.truncate(depth);
        let current = self.stack.get(depth - 1).copied().filter(|&i| {
            let open = &lists[i];
            if candidate.family.is_none() || open.family != candidate.family {
                return false;
            }
            match (open.attributes, candidate.attributes) {
                (None, None) => true,
                (Some(old), Some(new)) => {
                    !restart
                        && old.style == new.style
                        && old.delimiter == new.delimiter
                        && old.start.get().checked_add(open.items.len() as u64)
                            == Some(new.start.get())
                }
                _ => false,
            }
        });
        let index = if let Some(i) = current {
            i
        } else {
            self.stack.truncate(depth - 1);
            let parent = self.stack.last().copied();
            let i = lists.len();
            candidate.parent = parent.map(safe);
            lists.push(candidate);
            if let Some(j) = parent {
                lists[j]
                    .items
                    .last_mut()
                    .unwrap()
                    .push(ListBlock::List(safe(i)));
            }
            self.stack.push(i);
            i
        };
        lists[index].items.push(vec![ListBlock::Paragraph(mapped)]);
        Ok(())
    }
}
fn container(
    p: &EditorialParagraph,
    e: &EditorialDocument,
    native: &Native,
    budget: &mut u64,
) -> Result<ListContainer> {
    let placement = if let Some(i) = p.resolved_paragraph {
        e.resolved.paragraphs[idx(i)].scope
    } else {
        let mut pos = p.placement;
        loop {
            charge(budget, 1)?;
            let n = &e.resolved.ordered_nodes[idx(pos)];
            if matches!(
                native.name(n.node),
                "Footnote"
                    | "EndnoteRange"
                    | "Cell"
                    | "Story"
                    | "XmlStory"
                    | "TextFrame"
                    | "Table"
                    | "Group"
            ) {
                break pos;
            }
            let Some(parent) = n.parent else { break pos };
            pos = parent;
        }
    };
    Ok(ListContainer {
        placement,
        caption_node: p.caption_node,
    })
}
enum MarkerProjection {
    List(Option<OrderedListAttributes>),
    Text(String),
    NeutralizedBullet,
}
fn project_marker(
    properties: &Properties,
    level: Option<u8>,
    counters: &FamilyCounters,
    numbered: bool,
    list: bool,
    policy: GeneratedNumberPolicy,
) -> std::result::Result<MarkerProjection, Issue> {
    if !numbered && !list {
        return Ok(MarkerProjection::NeutralizedBullet);
    }
    let level = level.ok_or("invalid-list-level")?;
    if !numbered {
        return Ok(MarkerProjection::List(None));
    }
    let counter = counters
        .history
        .get(&level)
        .ok_or("unknown-numbering-continuation")?;
    let start = counter.value?;
    let style = counter.style?;
    let picture =
        property(properties, "NumberingExpression").ok_or("unsupported-numbering-expression")?;
    if list && let Some(delimiter) = delimiter(picture) {
        style.glyph(start)?;
        return Ok(MarkerProjection::List(Some(OrderedListAttributes {
            start,
            style,
            delimiter,
        })));
    }
    let label = render_label(picture, level, counter, &counters.branch)?;
    if list && policy != GeneratedNumberPolicy::Materialize {
        return Err("unrepresentable-list-expression");
    }
    Ok(MarkerProjection::Text(label))
}
fn diagnostic(issue: Issue, p: &EditorialParagraph) -> Diagnostic {
    let message = match issue {
        "unknown-numbering-continuation" => {
            "The native instructions do not establish the preceding counter in this scope"
        }
        "unknown-numbering-start" => {
            "The native instructions do not establish a valid starting value"
        }
        "invalid-list-level" => {
            "The list level has no enclosing native item, or is outside levels 1 through 9"
        }
        "missing-numbering-level" => {
            "The numbering expression references an unavailable higher level"
        }
        "unsupported-numbering-format" => {
            "The native numbering system or value has no qualified representation"
        }
        "unsupported-numbering-restart" => {
            "The native restart policy cannot be evaluated in this scope"
        }
        "unrepresentable-list-expression" => {
            "The native label cannot be represented by Pandoc ordered list attributes"
        }
        "conflicting-numbering-constituents" => {
            "Constituents of one native paragraph disagree about its numbering instructions"
        }
        "conflicting-numbering-decisions" => {
            "The retained constituents disagree about omitting their shared generated number"
        }
        "deleted-generated-number" => {
            "Deleting a materialized number requires an explicit number omission"
        }
        "unmapped" => "The materialized label uses an unresolved character style",
        _ => "The native numbering expression has no qualified label calculation",
    };
    Diagnostic {
        phase: "editorial-list".into(),
        severity: Severity::Error,
        code: issue.into(),
        message: message.into(),
        part: Some(p.source.part.clone()),
        locator: Some(p.source.locator),
    }
}

/// Resolution indexes identify break-bounded paragraphs even when the XML range is
/// shared. Captions preserve their native ownership through tag unwrapping.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MarkerOwner {
    Resolved(SafeInteger, Option<SafeInteger>),
    Bare(usize),
}
fn owner(paragraph: &EditorialParagraph, index: usize) -> MarkerOwner {
    paragraph
        .resolved_paragraph
        .map_or(MarkerOwner::Bare(index), |p| {
            MarkerOwner::Resolved(p, paragraph.caption_node)
        })
}
struct LogicalMarker {
    /// First retained member, or the first native member if mapping deleted the whole number.
    primary: usize,
    retained: bool,
    members: Vec<usize>,
    conflicting: bool,
    occurrence_omission: bool,
    reusable_omission: bool,
    conflicting_policies: bool,
}
impl LogicalMarker {
    fn omission(&self) -> Option<OmissionScope> {
        if self.occurrence_omission {
            Some(OmissionScope::Occurrence)
        } else if self.retained && self.reusable_omission {
            Some(OmissionScope::ReusableRule)
        } else {
            None
        }
    }
}
/// Gather instructions and decisions from every numbered/bulleted member before adding an
/// item, advancing a counter, or counting a loss. Plain constituents remain ordinary blocks.
fn logical_markers(
    e: &EditorialDocument,
    m: &MappedDocument,
    omit: &[OmitGeneratedNumber],
    budget: &mut u64,
) -> Result<BTreeMap<MarkerOwner, LogicalMarker>> {
    charge(budget, (omit.len() as u64).saturating_mul(80))?;
    let mut decisions = BTreeSet::new();
    for d in omit {
        if d.editorial != m.editorial || !decisions.insert(d.paragraph) {
            return Err(invalid("Unknown generation or repeated number omission"));
        }
    }
    let mut groups = BTreeMap::new();
    let mut mapped = m.paragraphs.iter().peekable();
    for (i, p) in e.paragraphs.iter().enumerate() {
        let mp = mapped.next_if(|mp| mp.paragraph == safe(i));
        let Some(target) = p.proposed_list_target() else {
            continue;
        };
        charge(budget, 192)?;
        let group = groups.entry(owner(p, i)).or_insert_with(|| LogicalMarker {
            primary: i,
            retained: false,
            members: vec![],
            conflicting: false,
            occurrence_omission: false,
            reusable_omission: true,
            conflicting_policies: false,
        });
        group.conflicting |= p.list_properties != e.paragraphs[group.primary].list_properties;
        group.members.push(i);
        if let Some(member) = mp {
            let numbered = target == MappingTarget::OrderedList;
            if numbered && decisions.remove(&safe(i)) {
                if group.occurrence_omission {
                    return Err(invalid("Repeated omission of one logical number"));
                }
                group.occurrence_omission = true;
            }
            // A named reusable loss only covers the logical number when all its
            // retained marker-bearing constituents authorize that loss.
            let reusable = numbered
                && member.rule.is_some_and(|r| {
                    m.profile.rules[idx(r)].generated_number_policy == GeneratedNumberPolicy::Omit
                });
            if group.retained {
                group.conflicting_policies |= group.reusable_omission != reusable;
            } else {
                group.primary = i;
                group.retained = true;
            }
            group.reusable_omission &= reusable;
        }
    }
    if !decisions.is_empty() {
        return Err(invalid(
            "An omission must identify a retained numbered paragraph",
        ));
    }
    Ok(groups)
}

pub(crate) fn analyze(
    id: MappedId,
    m: &MappedDocument,
    e: &EditorialDocument,
    c: &CompoundDocument,
    package: &Package,
    omit: &[OmitGeneratedNumber],
    mut budget: u64,
) -> Result<ListAnalysis> {
    let logical = logical_markers(e, m, omit, &mut budget)?;
    let native = Native {
        compound: c,
        package,
    };
    let scopes = family_scopes(&native, &mut budget)?;
    let marker_styles = MarkerStyles::new(e, m, &mut budget)?;
    let mut lists = vec![];
    let default_family = scopes
        .get_key_value("NumberingList/$ID/[Default]")
        .map(|(&id, _)| id);
    let mut excluded = BTreeMap::<_, Vec<_>>::new();
    for gap in e.excluded_numbering.iter().rev() {
        charge(&mut budget, 128)?;
        excluded
            .entry((gap.container, gap.family.as_deref().or(default_family)))
            .or_default()
            .push(gap);
    }
    let mut markers = vec![];
    let mut opened = BTreeMap::<ListContainer, OpenLists>::new();
    let mut counters = BTreeMap::<(ListContainer, Option<&str>), FamilyCounters>::new();
    let mut last_scope = BTreeMap::<Option<&str>, ListContainer>::new();
    let mut omitted = 0;
    let mut neutralized = 0;
    let mut mapped = m.paragraphs.iter().enumerate().peekable();
    // A deleted mapped paragraph still affects the original author's numbering sequence.
    for (pi, p) in e.paragraphs.iter().enumerate() {
        let mp = mapped.next_if(|(_, mp)| mp.paragraph == safe(pi));
        let scope = container(p, e, &native, &mut budget)?;
        charge(&mut budget, 192)?;
        let group = opened.entry(scope).or_default();
        let rule = mp
            .and_then(|(_, mp)| mp.rule)
            .map(|i| &m.profile.rules[idx(i)]);
        let target = rule.map(|r| &r.target);
        let properties = &p.list_properties;
        let Some(native_target) = p.proposed_list_target() else {
            if let Some((mi, _)) = mp {
                group.plain(
                    &mut lists,
                    safe(mi),
                    p,
                    matches!(
                        target,
                        None | Some(
                            MappingTarget::Para | MappingTarget::Plain | MappingTarget::Neutral
                        )
                    ),
                );
            }
            continue;
        };
        let logical = &logical[&owner(p, pi)];
        if logical.primary != pi {
            if let Some((mi, _)) = mp {
                group.plain(&mut lists, safe(mi), p, true);
            }
            continue;
        }
        let bytes = size(properties, budget)? + size(&p.source, budget)?;
        // Reserve instruction/provenance copies, label token expansion, list/item records,
        // the history indexes and a located diagnostic before constructing this occurrence.
        charge(&mut budget, bytes.saturating_mul(3) + 1024)?;
        let expr = property(properties, "NumberingExpression");
        charge(
            &mut budget,
            (expr.map_or(0, str::len) as u64).saturating_mul(20),
        )?;
        let family = property(properties, "AppliedNumberingList").or(default_family);
        let level = level(properties);
        let numbering_scope = family
            .and_then(|f| scopes.get(f))
            .copied()
            .unwrap_or_default();
        let numbered = native_target == MappingTarget::OrderedList;
        if logical.conflicting {
            // Any one of the disagreeing instructions could have affected its own
            // family and level. The next explicit reset in that scope can recover it.
            for &member in &logical.members {
                let source = &e.paragraphs[member];
                if source.proposed_list_target() == Some(MappingTarget::OrderedList) {
                    charge(&mut budget, 1024)?;
                    let source_family = property(&source.list_properties, "AppliedNumberingList")
                        .or(default_family);
                    let possible = counters.entry((scope, source_family)).or_default();
                    invalidate(
                        possible,
                        self::level(&source.list_properties),
                        p.resolved_paragraph.map_or(pi, idx),
                    );
                }
            }
        }
        let state = counters.entry((scope, family)).or_default();
        let logical_index = p.resolved_paragraph.map_or(pi, idx);
        if let Some(gaps) = excluded.get_mut(&(scope, family)) {
            while gaps
                .last()
                .is_some_and(|g| idx(g.resolved_paragraph) < logical_index)
            {
                let gap = gaps.pop().unwrap();
                charge(&mut budget, 1024)?;
                invalidate(state, gap.level, idx(gap.resolved_paragraph));
            }
        }
        if numbered && level.is_none() {
            invalidate(state, level, logical_index);
        }
        if numbered
            && !logical.conflicting
            && let Some(level) = level
        {
            let def = numbering_scope;
            let prior_scope = last_scope.insert(family, scope);
            let local = def.across_stories == Some(false)
                || def.across_stories == Some(true) && prior_scope == Some(scope);
            let enclosed = def.across_documents == Some(false) && def.across_stories == Some(false);
            let value = advance(properties, level, &state.history, enclosed, local);
            state.history.insert(
                level,
                Counter {
                    value,
                    style: NumberStyle::parse(property(properties, "NumberingFormat")),
                    occurrence: logical_index,
                    definite_occurrence: true,
                },
            );
        }
        if !logical.conflicting {
            if let Some(level) = level {
                state.enter(level, numbered);
            } else {
                state.branch.clear();
            }
        }
        let Some((mi, _)) = mp else {
            continue;
        };
        let list = matches!(
            target,
            None | Some(
                MappingTarget::NativeList | MappingTarget::OrderedList | MappingTarget::BulletList
            )
        );
        let policy = rule.map_or(GeneratedNumberPolicy::Preserve, |r| {
            r.generated_number_policy
        });
        let omit_scope = logical.omission();
        let projection = if logical.conflicting {
            Err("conflicting-numbering-constituents")
        } else if logical.conflicting_policies && omit_scope.is_none() {
            Err("conflicting-numbering-decisions")
        } else {
            project_marker(properties, level, state, numbered, list, policy)
        };
        let disposition = projection.and_then(|projection| match projection {
            MarkerProjection::NeutralizedBullet => {
                neutralized += 1;
                Ok(MarkerDisposition::NeutralizedBullet)
            }
            MarkerProjection::Text(label) => {
                // Omitting a generated label releases its marker-only style obligation.
                let rule = if omit_scope.is_none() {
                    marker_styles.rule(properties, e)?
                } else {
                    None
                };
                Ok(MarkerDisposition::Materialized { label, rule })
            }
            MarkerProjection::List(attributes) => {
                if omit_scope.is_none() {
                    let restart =
                        numbered && property(properties, "NumberingContinue") != Some("true");
                    group.item(
                        &mut lists,
                        SemanticList {
                            container: scope,
                            level: level.expect("qualified list level"),
                            family: family.map(str::to_owned),
                            attributes,
                            parent: None,
                            items: vec![],
                        },
                        safe(mi),
                        restart,
                    )?;
                }
                Ok(MarkerDisposition::Native)
            }
        });
        let disposition = if let Some(scope) = omit_scope {
            omitted += 1;
            MarkerDisposition::Omitted {
                scope,
                fallback_to_paragraph: list,
                diagnostic: disposition.err().map(|issue| diagnostic(issue, p)),
            }
        } else {
            disposition.unwrap_or_else(|issue| MarkerDisposition::Unresolved {
                diagnostic: diagnostic(issue, p),
            })
        };
        if matches!(disposition, MarkerDisposition::Native) {
            group.last_logical = p.resolved_paragraph;
        } else {
            group.stack.clear();
            group.last_logical = None;
        }
        let mut additional_constituents = Vec::new();
        for &member in logical.members.iter().filter(|&&i| i != pi) {
            let source = &e.paragraphs[member];
            let bytes = size(&source.source, budget)? + size(&source.list_properties, budget)?;
            charge(&mut budget, bytes.saturating_mul(2) + 128)?;
            additional_constituents.push(NumberingConstituent {
                editorial_paragraph: safe(member),
                placement: source.placement,
                source: source.source.clone(),
                properties: source.list_properties.clone(),
            });
        }
        markers.push(ListMarker {
            paragraph: safe(mi),
            editorial_paragraph: safe(pi),
            additional_constituents,
            numbering_scope,
            counter: level
                .filter(|_| numbered)
                .and_then(|level| state.history.get(&level)?.value.ok()),
            container: scope,
            source: p.source.clone(),
            placement: p.placement,
            properties: properties.clone(),
            disposition,
        });
    }
    Ok(ListAnalysis {
        mapped: id,
        method: "native-list-v1",
        lists,
        markers,
        omitted_numbers: safe(omitted),
        neutralized_bullets: safe(neutralized),
    })
}
