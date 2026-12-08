use super::*;
use geometry::{matrix, object, path, shape};
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

pub(super) struct Graph {
    pub relations: Vec<SourceRelation>,
    pub backing: Vec<SafeInteger>,
    pub missing_story_content: BTreeSet<usize>,
    spreads: Vec<usize>,
    xml: Vec<usize>,
    frames: BTreeMap<usize, usize>,
    ends: BTreeMap<usize, Vec<usize>>,
    insertions: BTreeMap<usize, Vec<usize>>,
    relocated: BTreeSet<usize>,
    referenced_stories: BTreeSet<usize>,
    consumed: BTreeSet<usize>,
}
pub(super) struct Placement {
    pub nodes: Vec<ResolvedNode>,
    pub stories: Vec<String>,
}
struct Figure<'a> {
    owner: usize,
    value: &'a str,
    label: bool,
}
#[derive(Default)]
struct Keys<'a> {
    by_marker: BTreeMap<String, Vec<usize>>,
    origins: BTreeMap<usize, Vec<usize>>,
    first_call: BTreeMap<usize, usize>,
    first_range: BTreeMap<usize, usize>,
    figures: Vec<Figure<'a>>,
    kombis: BTreeMap<String, (u8, usize)>,
    story_keys: BTreeMap<usize, String>,
}

// XPath's word class excludes punctuation, separators and control/other characters.
// The URI rule leaves a bare filename (without a path) unchanged.
static LABEL_EXTENSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.[^\pP\pZ\pC]+\z").unwrap());
static LINK_FILENAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A.+/(.+)\.[^\pP\pZ\pC]+\z").unwrap());

impl Keys<'_> {
    fn kombi_candidate(&mut self, key: &str, rank: u8, node: usize, b: &mut Budget) -> Result<()> {
        b.work(key.len())?;
        let candidate = (rank, node);
        if let Some(winner) = self.kombis.get_mut(key) {
            *winner = (*winner).min(candidate);
        } else {
            b.records(1)?;
            self.kombis.insert(b.string(key)?, candidate);
        }
        Ok(())
    }
    fn index_kombi_shape(&mut self, t: &Tree, shape: usize, b: &mut Budget) -> Result<()> {
        let group = t.nodes[shape].parent.filter(|&p| t.name(p) == "Group");
        let owner = group.unwrap_or(shape);
        // Each direct shape child supplies its own concatenated URI key to a group.
        // Only labels below such a shape participate in the group-label class.
        let mut links = String::new();
        for n in std::iter::once(shape).chain(t.descendants(shape, b)?) {
            if let Some(uri) = t.attr(n, "LinkResourceURI") {
                b.work(uri.len())?;
                let stem = LINK_FILENAME
                    .captures(uri)
                    .and_then(|c| c.get(1))
                    .map_or(uri, |v| v.as_str());
                b.bytes(stem.len())?;
                links.push_str(stem);
            }
            if t.name(n) == "KeyValuePair"
                && t.attr(n, "Key") == Some("letex:fileName")
                && let Some(label) = t.attr(n, "Value")
            {
                b.work(label.len())?;
                let stem = LABEL_EXTENSION
                    .find(label)
                    .map_or(label, |m| &label[..m.start()]);
                self.kombi_candidate(stem, if group.is_some() { 0 } else { 3 }, owner, b)?;
            }
        }
        self.kombi_candidate(&links, if group.is_some() { 1 } else { 2 }, owner, b)
    }
    fn figure_target(&self, token: &str, b: &mut Budget) -> Result<Option<usize>> {
        let mut winner = None;
        for figure in &self.figures {
            b.work(figure.value.len().saturating_add(token.len()))?;
            let rank = if figure.label && figure.value == token {
                0
            } else if !figure.label && figure.value.ends_with(token) {
                1
            } else {
                continue;
            };
            let candidate = (rank, figure.owner);
            if winner.is_none_or(|best| candidate < best) {
                winner = Some(candidate);
            }
        }
        Ok(winner.map(|(_, target)| target))
    }
}

fn native_text(t: &Tree, i: usize, b: &mut Budget) -> Result<String> {
    let mut s = String::new();
    for j in t.descendants(i, b)? {
        if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = &t.nodes[j].xml.kind {
            b.bytes(value.len())?;
            s.push_str(value);
        }
    }
    Ok(s)
}

fn content_text(t: &Tree, i: usize, b: &mut Budget) -> Result<String> {
    if t.name(i) == "Content" {
        return native_text(t, i, b);
    }
    let mut value = String::new();
    for c in t.descendants(i, b)? {
        if t.name(c) == "Content" {
            let s = native_text(t, c, b)?;
            if !s.trim_matches([' ', '\t', '\n', '\r']).is_empty() {
                b.bytes(s.len())?;
                value.push_str(&s);
            }
        }
    }
    Ok(value)
}

/// The XSLT groups on the *string* after keeping two fractional digits, then
/// sorts each group by numeric value. Thus "1.10" and "1.1" are distinct
/// groups whose equal numeric sort keys preserve first appearance.
fn group_coordinate(value: f64, b: &mut Budget) -> Result<(String, f64)> {
    if !value.is_finite() {
        return Err(EngineError::new(
            "invalid_geometry",
            "resolve",
            "Non-finite grouped coordinate",
        ));
    }
    b.indexes(1)?;
    if value != 0. && !(1e-6..1e6).contains(&value.abs()) {
        // XPath renders these doubles in scientific notation; no decimal-only
        // suffix matches the source regular expression.
        return Ok((format!("{value:e}"), value));
    }
    let mut spelling = value.to_string();
    if let Some(dot) = spelling.find('.') {
        spelling.truncate(spelling.len().min(dot + 3));
    }
    let number = spelling.parse().expect("finite decimal double");
    Ok((spelling, number))
}

fn add_index(
    map: &mut BTreeMap<usize, Vec<usize>>,
    key: usize,
    value: usize,
    b: &mut Budget,
) -> Result<()> {
    b.records(1)?;
    map.entry(key).or_default().push(value);
    Ok(())
}
fn xml_root(t: &Tree, i: usize) -> bool {
    let Some(p) = t.nodes[i].parent else {
        return false;
    };
    t.nodes[p]
        .xml
        .element_name()
        .is_some_and(|n| n.namespace.as_deref() == Some(PACKAGING) && n.local == "Spread")
        && t.nodes[p]
            .parent
            .is_some_and(|doc| t.name(doc) == "Document" && t.nodes[doc].parent.is_none())
}
impl Graph {
    fn relation(
        &mut self,
        kind: RelationKind,
        source: usize,
        target: Option<usize>,
        value: Option<String>,
        number: Option<i64>,
        b: &mut Budget,
    ) -> Result<()> {
        b.records(1)?;
        self.relations.push(SourceRelation {
            kind,
            source: safe(source),
            target: target.map(safe),
            value,
            number,
        });
        Ok(())
    }
    fn consume(&mut self, i: usize, b: &mut Budget) -> Result<()> {
        b.indexes(1)?;
        self.consumed.insert(i);
        Ok(())
    }
    fn move_to(&mut self, i: usize, target: usize, b: &mut Budget) -> Result<()> {
        add_index(&mut self.insertions, i, target, b)?;
        b.indexes(1)?;
        self.relocated.insert(target);
        Ok(())
    }
    pub(super) fn index(
        t: &Tree,
        frames: &[ResolvedFrame],
        b: &mut Budget,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<Self> {
        let mut g = Self {
            missing_story_content: BTreeSet::new(),
            relations: vec![],
            backing: vec![],
            spreads: vec![],
            xml: vec![],
            frames: BTreeMap::new(),
            ends: BTreeMap::new(),
            insertions: BTreeMap::new(),
            relocated: BTreeSet::new(),
            referenced_stories: BTreeSet::new(),
            consumed: BTreeSet::new(),
        };
        let mut keys = Keys::default();
        for f in frames {
            let i = f.node.get() as usize;
            if let Some(s) = f.story {
                let s = s.get() as usize;
                b.indexes(1)?;
                g.frames.insert(i, s);
                if t.attr(i, "PreviousTextFrame") == Some("n") {
                    add_index(&mut keys.origins, s, i, b)?;
                }
            }
        }
        let mut start = None;
        let mut calls = BTreeMap::<usize, i64>::new();
        for i in 0..t.nodes.len() {
            let story = t.nodes[i].story;
            let id = t.attr(i, "Self");
            match t.name(i) {
                "EndnoteOption" if t.nodes[i].parent.is_some_and(|p| t.name(p) == "Document") => {
                    start = t
                        .attr(i, "StartEndnoteNumberAt")
                        .map(|v| v.parse::<i64>())
                        .transpose()
                        .map_err(|_| {
                            EngineError::new(
                                "invalid_endnote_number",
                                "resolve",
                                "Invalid endnote start",
                            )
                        })?;
                }
                "Spread" if xml_root(t, i) => {
                    b.indexes(1)?;
                    g.spreads.push(i);
                }
                "XmlStory" => {
                    b.indexes(1)?;
                    if t.nodes[i].backing {
                        g.backing.push(safe(i));
                    } else {
                        g.xml.push(i);
                    }
                }
                "Endnote" if story.is_some() => {
                    b.indexes(1)?;
                    keys.first_call.entry(story.unwrap()).or_insert(i);
                }
                "EndnoteRange" if story.is_some() => {
                    b.indexes(1)?;
                    keys.first_range.entry(story.unwrap()).or_insert(i);
                }
                _ => (),
            }
            if t.attr(i, "AppliedConditions") == Some("Condition/StoryID") {
                let value = content_text(t, i, b)?;
                if let Some(s) = story {
                    b.records(1)?;
                    b.bytes(value.len())?;
                    keys.story_keys.entry(s).or_default().push_str(&value);
                }
                g.relation(RelationKind::StoryId, i, story, Some(value), None, b)?;
            }
            if matches!(t.name(i), "Rectangle" | "Polygon" | "Oval") {
                keys.index_kombi_shape(t, i, b)?;
            }
            let label = t.name(i) == "KeyValuePair" && t.attr(i, "Key") == Some("letex:fileName");
            let file = if label {
                t.attr(i, "Value")
            } else {
                t.attr(i, "LinkResourceURI")
            };
            if let Some(value) = file {
                let mut parent = Some(i);
                while let Some(p) = parent {
                    b.work(1)?;
                    if matches!(t.name(p), "Oval" | "Polygon" | "Rectangle")
                        || (label && t.name(p) == "Group")
                    {
                        b.records(1)?;
                        keys.figures.push(Figure {
                            owner: p,
                            value,
                            label,
                        });
                    }
                    parent = t.nodes[p].parent;
                }
            }
            if id.is_some() && t.name(i) == "Story" && t.unique("Story", id).is_none() {
                t.warning(
                    i,
                    "duplicate_story_identity",
                    "Ambiguous native Story Self",
                    b,
                    diagnostics,
                )?;
            }
        }
        for (s, key) in keys.story_keys {
            if !key.trim_matches([' ', '\n', '\r', '\t']).is_empty() {
                b.records(1)?;
                keys.by_marker.entry(key).or_default().push(s);
            }
        }
        keys.story_keys = BTreeMap::new();
        for i in 0..t.nodes.len() {
            match t.attr(i, "AppliedConditions") {
                Some("Condition/StoryRef") => {
                    for c in t.descendants(i, b)? {
                        if t.name(c) == "Content" {
                            let value = native_text(t, c, b)?;
                            g.anchor(t, &keys, c, value, false, b, diagnostics)?;
                        }
                    }
                }
                Some("Condition/FigureRef") => {
                    let children = &t.nodes[i].children;
                    let mut start = 0;
                    for (position, &child) in children.iter().enumerate() {
                        if t.name(child) == "Br" {
                            g.figure_group(t, &keys, &children[start..position], b, diagnostics)?;
                            start = position + 1;
                        }
                    }
                    g.figure_group(t, &keys, &children[start..], b, diagnostics)?;
                }
                Some("Condition/PageStart" | "Condition/PageEnd") => {
                    let value = content_text(t, i, b)?;
                    g.relation(
                        RelationKind::PaginationCondition,
                        i,
                        None,
                        Some(value),
                        None,
                        b,
                    )?;
                }
                _ => (),
            }
            let story = t.nodes[i].story;
            let relation = match t.name(i) {
                "Endnote" => {
                    let mut number = None;
                    if let (Some(story), Some(start)) = (story, start) {
                        b.indexes(1)?;
                        let offset = calls.entry(story).or_default();
                        number = Some(
                            start
                                .checked_add(*offset)
                                .filter(|v| v.unsigned_abs() <= MAX_SAFE_INTEGER)
                                .ok_or_else(|| {
                                    EngineError::new(
                                        "invalid_endnote_number",
                                        "resolve",
                                        "Endnote exceeds JSON integer range",
                                    )
                                })?,
                        );
                        *offset += 1;
                    }
                    Some((
                        RelationKind::Endnote,
                        t.unique("EndnoteRange", t.attr(i, "EndnoteTextRange")),
                        None,
                        number,
                    ))
                }
                "EndnoteRange" => Some((
                    RelationKind::EndnoteRange,
                    t.unique("Endnote", t.attr(i, "SourceEndnote")),
                    None,
                    None,
                )),
                "Footnote" => Some((RelationKind::Footnote, None, None, None)),
                "Note" => {
                    let mut marker = None;
                    for c in t.descendants(i, b)? {
                        if t.name(c) == "Content" {
                            let v = native_text(t, c, b)?;
                            if ["Page_", "PageStart_", "PageEnd_"]
                                .iter()
                                .any(|s| v.contains(s))
                            {
                                marker = Some(v);
                                break;
                            }
                        }
                    }
                    let kind = if marker.is_some() {
                        RelationKind::PaginationNote
                    } else {
                        g.consume(i, b)?;
                        RelationKind::RevisionNote
                    };
                    Some((kind, None, marker, None))
                }
                "PageReference" => {
                    let frame =
                        story
                            .and_then(|s| keys.origins.get(&s))
                            .and_then(|v| match v.as_slice() {
                                [one] => Some(*one),
                                _ => None,
                            });
                    let page = if let Some(f) =
                        frame.filter(|&f| t.attr(f, "NextTextFrame") == Some("n"))
                        && let Some(p) = t.nodes[f].parent
                    {
                        b.work(t.nodes[p].children.len())?;
                        t.nodes[p]
                            .children
                            .iter()
                            .copied()
                            .take_while(|&n| n < f)
                            .find(|&n| t.name(n) == "Page")
                    } else {
                        None
                    };
                    Some((RelationKind::PageReference, page, None, None))
                }
                "XMLElement" if t.attr(i, "XMLContent").is_some() => {
                    let id = t.attr(i, "XMLContent");
                    let target = [
                        "Story",
                        "XmlStory",
                        "Rectangle",
                        "Image",
                        "Group",
                        "Oval",
                        "Polygon",
                        "TextFrame",
                        "Table",
                        "Cell",
                    ]
                    .iter()
                    .find_map(|k| t.unique(k, id));
                    Some((
                        RelationKind::XmlContent,
                        target,
                        Some(b.string(id.unwrap())?),
                        None,
                    ))
                }
                _ => None,
            };
            if let Some((kind, target, value, number)) = relation {
                if target.is_none()
                    && matches!(kind, RelationKind::Endnote | RelationKind::EndnoteRange)
                {
                    t.warning(
                        i,
                        "unresolved_endnote",
                        "Missing or ambiguous endnote counterpart",
                        b,
                        diagnostics,
                    )?;
                }
                g.relation(kind, i, target, value, number, b)?;
            }
        }
        for (end_story, range) in keys.first_range {
            if t.attr(end_story, "IsEndnoteStory") != Some("true") {
                continue;
            }
            let call = t.unique("Endnote", t.attr(range, "SourceEndnote"));
            if let Some(call) = call
                && let Some(s) = t.nodes[call].story
                && keys.first_call.get(&s) == Some(&call)
                && !keys.origins.get(&end_story).is_some_and(|origins| {
                    origins
                        .iter()
                        .any(|f| g.relocated.contains(&t.nodes[*f].group.unwrap_or(*f)))
                })
            {
                add_index(&mut g.ends, s, end_story, b)?;
            }
        }
        for i in 0..t.nodes.len() {
            if t.nodes[i]
                .story
                .is_some_and(|s| g.referenced_stories.contains(&s))
                && t.attr(i, "AppliedConditions") == Some("Condition/StoryID")
            {
                g.consume(i, b)?;
                let mut parent = t.nodes[i].parent;
                while let Some(n) = parent {
                    b.work(1)?;
                    if t.name(n) == "HiddenText" {
                        if !t.descendants(n, b)?.any(|c| {
                            matches!(
                                t.attr(c, "AppliedConditions"),
                                Some("Condition/FigureRef" | "Condition/StoryRef")
                            )
                        }) {
                            g.consume(n, b)?;
                        }
                        break;
                    }
                    if t.nodes[n].story != t.nodes[i].story {
                        break;
                    }
                    parent = t.nodes[n].parent;
                }
            }
        }
        Ok(g)
    }
    fn figure_group(
        &mut self,
        t: &Tree,
        k: &Keys,
        children: &[usize],
        b: &mut Budget,
        d: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        let Some(&first) = children
            .iter()
            .find(|&&n| t.nodes[n].xml.element_name().is_some())
        else {
            return Ok(());
        };
        let mut text = String::new();
        for &n in children {
            let part = content_text(t, n, b)?;
            b.bytes(part.len())?;
            text.push_str(&part);
        }
        for token in text.split_ascii_whitespace() {
            let token = b.string(token)?;
            self.anchor(t, k, first, token, true, b, d)?;
        }
        if self.insertions.contains_key(&first) {
            for &n in children {
                if n != first {
                    self.consume(n, b)?;
                }
            }
        }
        Ok(())
    }
    fn anchor(
        &mut self,
        t: &Tree,
        k: &Keys,
        i: usize,
        value: String,
        figure: bool,
        b: &mut Budget,
        d: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        let story = t.nodes[i].story;
        let marker = if figure {
            None
        } else {
            k.by_marker.get(&value)
        };
        let mut target = None;
        let mut duplicate = false;
        if let Some(stories) = marker {
            match stories.as_slice() {
                [s] if Some(*s) != story => {
                    b.indexes(1)?;
                    self.referenced_stories.insert(*s);
                    if let Some([frame]) = k.origins.get(s).map(Vec::as_slice) {
                        let enclosing = t.nodes[*frame].group.unwrap_or(*frame);
                        // A conventional inline frame in the referring story wins over its marker.
                        if t.nodes[*frame].story == story && enclosing == *frame {
                            t.warning(
                                i,
                                "ConventionallyAnchored",
                                "Using the existing inline frame",
                                b,
                                d,
                            )?;
                            target = Some(*frame);
                            duplicate = true;
                        } else {
                            target = Some(enclosing);
                        }
                    } else {
                        t.warning(
                            i,
                            "unresolved_story_origin",
                            "Expected one origin frame for StoryRef",
                            b,
                            d,
                        )?;
                    }
                }
                [same_story] => {
                    b.indexes(1)?;
                    self.referenced_stories.insert(*same_story);
                    self.consume(i, b)?;
                    target = Some(*same_story);
                    duplicate = true;
                }
                _ => {
                    t.warning(
                        i,
                        "MULT_StoryID",
                        "Multiple StoryID targets; preserving the original marker",
                        b,
                        d,
                    )?;
                }
            }
        } else {
            target = if figure {
                k.figure_target(&value, b)?
            } else {
                k.kombis.get(&value).map(|&(_, owner)| {
                    if let Some(s) = t.nodes[owner].story
                        && let Some([origin]) = k.origins.get(&s).map(Vec::as_slice)
                    {
                        t.nodes[*origin].group.unwrap_or(*origin)
                    } else {
                        owner
                    }
                })
            };
            if target.is_none() {
                if !figure {
                    b.indexes(1)?;
                    self.missing_story_content.insert(i);
                }
                t.warning(
                    i,
                    if figure { "NO_Figure" } else { "NO_Story" },
                    "No matching native anchor target",
                    b,
                    d,
                )?;
            }
        }
        if let Some(target) = target
            && !duplicate
        {
            self.move_to(i, target, b)?;
        }
        self.relation(
            if figure {
                RelationKind::FigureRef
            } else {
                RelationKind::StoryRef
            },
            i,
            target,
            Some(value),
            None,
            b,
        )
    }
    fn group_children(&self, t: &Tree, i: usize, b: &mut Budget) -> Result<Vec<usize>> {
        let labeled = t
            .child(i, "Properties")
            .and_then(|p| t.child(p, "Label"))
            .is_some_and(|p| {
                t.nodes[p].children.iter().any(|&k| {
                    t.name(k) == "KeyValuePair"
                        && t.attr(k, "Key") == Some("letex:fileName")
                        && t.attr(k, "Value").is_some_and(|s| !s.trim().is_empty())
                })
            });
        let mut nested = vec![];
        let mut points = vec![];
        let mut rows = BTreeMap::<String, (usize, BTreeMap<String, usize>)>::new();
        for &c in &t.nodes[i].children {
            if labeled {
                // The labeled group itself remains the source of its composite graphic.
                if t.name(c) == "TextFrame" {
                    b.indexes(1)?;
                    nested.push(c);
                }
            } else if t.name(c) == "Group" {
                b.indexes(1)?;
                nested.push(c);
            } else if let Some([x, y]) = path(t, c, b)?.top_left {
                let m = matrix(t, c, b)?;
                let (y_key, y_value) = group_coordinate(y + m[5], b)?;
                let (x_key, x_value) = group_coordinate(x + m[4], b)?;
                b.records(2)?;
                let (row, columns) = rows.entry(y_key).or_insert_with(|| (c, BTreeMap::new()));
                let col = *columns.entry(x_key).or_insert(c);
                b.indexes(2)?;
                points.push((y_value, *row, x_value, col, c));
            }
        }
        points.sort_unstable_by(|a, b| a.partial_cmp(b).expect("finite grouped coordinates"));
        // The XPath union of source Group nodes and temporary sorted points visits
        // source-document subgroups first in the pinned Saxon document order.
        b.indexes(points.len())?;
        nested.extend(points.into_iter().map(|(_, _, _, _, c)| c));
        Ok(nested)
    }

    pub(super) fn place(
        &self,
        t: &Tree,
        workspace: &WorkspaceBoundary,
        effects: &ResolutionEffects,
        b: &mut Budget,
    ) -> Result<Placement> {
        let mut on = BTreeMap::new();
        let mut denied = BTreeSet::new();
        for o in &workspace.objects {
            b.indexes(1)?;
            on.insert(o.node.get() as usize, o.on_workspace);
            if o.decision == Some(false) {
                b.indexes(1)?;
                denied.insert(o.node.get() as usize);
            }
        }
        let on = |n: &usize| effects.include_off_workspace || on.get(n) == Some(&true);
        let origin = |n: usize| {
            t.name(n) == "TextFrame"
                && t.attr(n, "PreviousTextFrame") == Some("n")
                && on(&n)
                && !self.relocated.contains(&n)
        };
        let mut stack = vec![];
        let mut result = Placement {
            stories: vec![],
            nodes: vec![],
        };
        let mut active = BTreeSet::new();
        #[derive(Clone, Copy)]
        enum Visit {
            Leave(usize),
            Enter {
                node: usize,
                parent: Option<SafeInteger>,
                anchored: bool,
            },
        }
        let push = |s: &mut Vec<Visit>, b: &mut Budget, node, parent, anchored| -> Result<()> {
            b.indexes(1)?;
            b.work(1)?;
            s.push(Visit::Enter {
                node,
                parent,
                anchored,
            });
            Ok(())
        };
        for &root in self.xml.iter().rev() {
            push(&mut stack, b, root, None, false)?;
        }
        for &s in self.spreads.iter().rev() {
            for &n in t.nodes[s].children.iter().rev() {
                let name = t.name(n);
                if origin(n)
                    || shape(name)
                    || (name == "Group"
                        && t.descendants(n, b)?.any(|c| origin(c) || shape(t.name(c))))
                {
                    push(&mut stack, b, n, None, false)?;
                }
            }
        }
        while let Some(visit) = stack.pop() {
            let (i, parent, anchored) = match visit {
                Visit::Enter {
                    node,
                    parent,
                    anchored,
                } => (node, parent, anchored),
                Visit::Leave(node) => {
                    active.remove(&node);
                    continue;
                }
            };
            let name = t.name(i);
            if (!effects.include_off_workspace && !anchored && denied.contains(&i))
                || self.consumed.contains(&i)
                || (!anchored && self.relocated.contains(&i))
                || (name == "Change" && t.attr(i, "ChangeType") == Some("DeletedText"))
                || name == "MetadataPacketPreference"
                || (effects.discard_tagging && matches!(name, "XMLAttribute" | "XMLInstruction"))
                || (!anchored && shape(name) && t.nodes[i].spread.is_some() && !on(&i))
            {
                continue;
            }
            if object(name) || matches!(name, "Story" | "XmlStory") {
                b.indexes(1)?;
                if !active.insert(i) {
                    let mut err = EngineError::new(
                        "source_placement_cycle",
                        "resolve",
                        "Source reference re-enters its active placement path",
                    )
                    .in_part(t.nodes[i].part);
                    err.set_locator(Some(t.nodes[i].xml.locator));
                    return Err(err);
                }
                b.indexes(1)?;
                stack.push(Visit::Leave(i));
            }
            let unwrap = self.insertions.contains_key(&i)
                || (name == "Change"
                    && matches!(t.attr(i, "ChangeType"), Some("InsertedText" | "MovedText")))
                || (name == "XMLElement" && effects.discard_tagging);
            let parent = if unwrap {
                parent
            } else {
                let slot = safe(result.nodes.len());
                b.indexes(1)?;
                result.nodes.push(ResolvedNode {
                    node: safe(i),
                    parent,
                });
                Some(slot)
            };
            if matches!(name, "Story" | "XmlStory")
                && let Some(id) = t.attr(i, "Self")
            {
                b.records(1)?;
                result.stories.push(b.string(id)?);
            }
            if let Some(targets) = self.insertions.get(&i) {
                for &target in targets.iter().rev() {
                    push(&mut stack, b, target, parent, true)?;
                }
                continue;
            }
            match name {
                "TextFrame" | "EndnoteTextFrame" => {
                    if t.attr(i, "PreviousTextFrame") == Some("n")
                        && let Some(&story) = self.frames.get(&i)
                    {
                        if let Some(ends) = self.ends.get(&story) {
                            for &e in ends.iter().rev() {
                                push(&mut stack, b, e, parent, false)?;
                            }
                        }
                        push(&mut stack, b, story, parent, false)?;
                    }
                }
                "Group" => {
                    for c in self.group_children(t, i, b)?.into_iter().rev() {
                        push(&mut stack, b, c, parent, false)?;
                    }
                }
                _ => {
                    for &c in t.nodes[i].children.iter().rev() {
                        push(&mut stack, b, c, parent, false)?;
                    }
                }
            }
        }
        Ok(result)
    }
}
