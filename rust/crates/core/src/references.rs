//! Native graph extraction runs on the unfiltered compound. Edges refer to physical
//! occurrences; the Hub draft later selects and numbers their ordered placements.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::btree_map::Entry;

#[path = "index.rs"]
mod index;
#[path = "notes.rs"]
mod notes;

pub(crate) fn edge_problem(graph: &ReferenceGraph, e: &ReferenceEdge) -> Option<&'static str> {
    if !graph.nodes.contains_key(&e.source) {
        return Some("missing_source");
    }
    if e.owner.is_some_and(|o| !graph.nodes.contains_key(&o)) {
        return Some("missing_owner");
    }
    let kind = graph.nodes[&e.source].kind.as_str();
    let owner = e.owner.map(|id| graph.nodes[&id].kind.as_str());
    let (source_ok, owner_ok) = match e.usage {
        ReferenceUse::Hyperlink => (
            matches!(
                kind,
                "HyperlinkTextSource" | "CrossReferenceSource" | "HyperlinkPageItemSource"
            ),
            owner == Some("Hyperlink")
                || (owner.is_none() && matches!(e.target, ReferenceTarget::Unresolved { .. })),
        ),
        ReferenceUse::PageItem => (kind == "HyperlinkPageItemSource", owner.is_none()),
        ReferenceUse::PageDestination => (kind == "HyperlinkPageDestination", owner.is_none()),
        ReferenceUse::FootnoteCall => (kind == "Footnote", owner.is_none()),
        ReferenceUse::EndnoteCall => (kind == "Endnote", owner.is_none()),
        // The builder represents the ACE marker processing instruction with an empty element kind.
        ReferenceUse::EndnoteBacklink => (kind.is_empty(), owner == Some("EndnoteRange")),
        ReferenceUse::IndexPlacement | ReferenceUse::IndexSourcePage => {
            (kind == "PageReference", owner.is_none())
        }
        ReferenceUse::See | ReferenceUse::SeeAlso => {
            (kind == "CrossReference", owner == Some("Topic"))
        }
    };
    if !source_ok {
        return Some("wrong_source_kind");
    }
    if !owner_ok {
        return Some("wrong_owner_kind");
    }
    match &e.target {
        ReferenceTarget::Unresolved { reason } => Some(reason),
        ReferenceTarget::External { href, destination } => {
            if href.is_empty() || e.usage != ReferenceUse::Hyperlink {
                return Some("invalid_external_target");
            }
            if destination.is_some_and(|id| {
                graph.nodes.get(&id).is_none_or(|n| {
                    !matches!(
                        n.kind.as_str(),
                        "HyperlinkURLDestination" | "HyperlinkExternalPageDestination"
                    )
                })
            }) {
                return Some("wrong_target_kind");
            }
            None
        }
        ReferenceTarget::Internal { node } => {
            let Some(n) = graph.nodes.get(node) else {
                return Some("missing_target");
            };
            let correct = match e.usage {
                ReferenceUse::Hyperlink => matches!(
                    n.kind.as_str(),
                    "ParagraphDestination"
                        | "HyperlinkTextDestination"
                        | "HyperlinkPageDestination"
                ),
                ReferenceUse::PageDestination | ReferenceUse::IndexSourcePage => n.kind == "Page",
                ReferenceUse::FootnoteCall => n.kind == "Footnote" && *node == e.source,
                ReferenceUse::EndnoteCall => n.kind == "EndnoteRange",
                ReferenceUse::EndnoteBacklink => n.kind == "Endnote",
                ReferenceUse::IndexPlacement | ReferenceUse::See | ReferenceUse::SeeAlso => {
                    n.kind == "Topic"
                }
                ReferenceUse::PageItem => matches!(
                    n.kind.as_str(),
                    "Rectangle"
                        | "Oval"
                        | "Polygon"
                        | "GraphicLine"
                        | "Group"
                        | "TextFrame"
                        | "Image"
                        | "EPS"
                        | "PDF"
                ),
            };
            (!correct).then_some("wrong_target_kind")
        }
    }
}
pub fn validate_references(graph: &ReferenceGraph) -> Vec<Diagnostic> {
    let mut diagnostics = graph.diagnostics.clone();
    for e in &graph.edges {
        if let Some(reason) = edge_problem(graph, e) {
            let source = graph.nodes.get(&e.source).map(|n| &n.source);
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: reason.into(),
                phase: "resolve".into(),
                message: "Reference has no unique usable destination".into(),
                part: source.map(|s| s.part.clone()),
                locator: source.map(|s| s.locator),
            });
        }
    }
    diagnostics
}
pub(super) fn diagnostics(graph: &ReferenceGraph, b: &mut Budget) -> Result<Vec<Diagnostic>> {
    for d in &graph.diagnostics {
        b.records(1)?;
        b.bytes(
            d.part.as_ref().map_or(0, String::len) + d.message.len() + d.code.len() + d.phase.len(),
        )?;
    }
    for e in &graph.edges {
        b.work(1)?;
        if edge_problem(graph, e).is_some() {
            b.records(1)?;
            b.bytes(graph.nodes[&e.source].source.part.len())?;
        }
    }
    Ok(validate_references(graph))
}

fn missing(reason: &'static str) -> ReferenceTarget {
    ReferenceTarget::Unresolved { reason }
}
fn internal(i: usize) -> ReferenceTarget {
    ReferenceTarget::Internal { node: safe(i) }
}
fn unique(ids: Option<&Vec<usize>>) -> ReferenceTarget {
    match ids.map(Vec::as_slice) {
        Some([one]) => internal(*one),
        Some([_, _, ..]) => missing("ambiguous_target"),
        _ => missing("missing_target"),
    }
}
struct Builder<'a, 't> {
    tree: &'t Tree<'a>,
    graph: ReferenceGraph,
    occurrences: BTreeMap<(&'a str, Locator), usize>,
}
impl<'a> Builder<'a, '_> {
    fn node(&mut self, i: usize, b: &mut Budget) -> Result<()> {
        if let Entry::Vacant(entry) = self.graph.nodes.entry(safe(i)) {
            b.records(2)?;
            let source = self.tree.source(i, b)?;
            b.work(source.part.len())?;
            let n = &self.tree.nodes[i];
            let occurrence = self
                .occurrences
                .entry((n.part, source.locator))
                .or_default();
            let mut hash = Sha256::new();
            hash.update(n.part.as_bytes());
            for v in [
                source.locator.line.get(),
                source.locator.column.get(),
                *occurrence as u64,
            ] {
                hash.update(v.to_be_bytes());
            }
            *occurrence += 1;
            entry.insert(ReferenceNode {
                source,
                identity: format!("ref-{:x}", hash.finalize()),
                kind: b.string(self.tree.name(i))?,
            });
        }
        Ok(())
    }
    fn edge(
        &mut self,
        source: usize,
        owner: Option<usize>,
        usage: ReferenceUse,
        target: ReferenceTarget,
        number: Option<i64>,
        b: &mut Budget,
    ) -> Result<()> {
        b.records(1)?;
        self.node(source, b)?;
        if let Some(i) = owner {
            self.node(i, b)?;
        }
        match &target {
            ReferenceTarget::Internal { node } => self.node(node.get() as usize, b)?,
            ReferenceTarget::External {
                destination: Some(node),
                ..
            } => {
                let destination = node.get() as usize;
                self.node(destination, b)?;
                if self.tree.name(destination) == "HyperlinkExternalPageDestination" {
                    self.tree.warning(
                        destination,
                        "external_page_not_portable",
                        "Native external-page link does not provide portable navigation between chapter outputs",
                        b,
                        &mut self.graph.diagnostics,
                    )?;
                }
            }
            _ => (),
        }
        self.graph.edges.push(ReferenceEdge {
            source: safe(source),
            owner: owner.map(safe),
            usage,
            target,
            per_story_number: number,
        });
        Ok(())
    }
}
fn text(t: &Tree, i: usize, b: &mut Budget) -> Result<String> {
    let mut value = String::new();
    for c in t.descendants(i, b)? {
        if let XmlNodeKind::Text { value: s } | XmlNodeKind::Cdata { value: s } =
            &t.nodes[c].xml.kind
        {
            b.bytes(s.len())?;
            value.push_str(s);
        }
    }
    Ok(value)
}
fn windows_drive_rooted(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn file_href(path: &str, key: &str, b: &mut Budget) -> Result<String> {
    use std::fmt::Write as _;
    b.bytes(
        path.len()
            .saturating_mul(3)
            .saturating_add(key.len())
            .saturating_add(16),
    )?;
    let mut out = String::from("file:");
    if windows_drive_rooted(path) {
        out.push('/');
    }
    for c in path.bytes() {
        if c == b'\\' {
            out.push('/');
        } else if c.is_ascii_alphanumeric() || b"-._~:/".contains(&c) {
            out.push(c.into());
        } else {
            write!(out, "%{c:02X}").unwrap();
        }
    }
    write!(out, "#id_DUK_{key}").unwrap();
    Ok(out)
}

fn is_uri_path(path: &str) -> bool {
    path.split_once(':').is_some_and(|(prefix, rest)| {
        let mut bytes = prefix.bytes();
        bytes.next().is_some_and(|c| c.is_ascii_alphabetic())
            && bytes.all(|c| c.is_ascii_alphanumeric() || b"+.-".contains(&c))
            && (rest.starts_with("//") || !windows_drive_rooted(path))
    })
}

fn external_page_target(t: &Tree, i: usize, key: &str, b: &mut Budget) -> Result<ReferenceTarget> {
    let Some(index) = t.attr(i, "DestinationPageIndex") else {
        return Ok(missing("missing_page_index"));
    };
    b.work(index.len())?;
    if !index.bytes().all(|c| c.is_ascii_digit())
        || index.parse::<u64>().map_or(true, |n| n > MAX_SAFE_INTEGER)
    {
        return Ok(missing("invalid_page_index"));
    }
    let path = t.attr(i, "DocumentPath").unwrap_or("");
    b.work(path.len())?;
    if path.trim().is_empty() {
        return Ok(missing("missing_external_file"));
    }
    if path.chars().any(char::is_control) || is_uri_path(path) {
        return Ok(missing("invalid_external_file"));
    }
    Ok(ReferenceTarget::External {
        href: file_href(path, key, b)?,
        destination: Some(safe(i)),
    })
}

fn destination_kind(name: &str) -> bool {
    matches!(
        name,
        "ParagraphDestination"
            | "HyperlinkTextDestination"
            | "HyperlinkURLDestination"
            | "HyperlinkPageDestination"
            | "HyperlinkExternalPageDestination"
    )
}
#[derive(Default)]
struct Links<'a> {
    by_source: BTreeMap<&'a str, Vec<usize>>,
    by_self: BTreeMap<&'a str, Vec<usize>>,
    by_key: BTreeMap<&'a str, Vec<usize>>,
    items: BTreeMap<&'a str, Vec<usize>>,
}
impl<'a> Links<'a> {
    fn index(t: &Tree<'a>, b: &mut Budget) -> Result<Self> {
        let mut links = Self::default();
        for i in 0..t.nodes.len() {
            let (map, key) = match t.name(i) {
                "Hyperlink" => (&mut links.by_source, "Source"),
                name if destination_kind(name) => {
                    if let Some(id) = t.attr(i, "Self") {
                        b.indexes(2)?;
                        links.by_self.entry(id).or_default().push(i);
                    }
                    (&mut links.by_key, "DestinationUniqueKey")
                }
                "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "Group" | "TextFrame"
                | "Image" | "EPS" | "PDF" => (&mut links.items, "Self"),
                _ => continue,
            };
            if let Some(k) = t.attr(i, key) {
                b.indexes(2)?;
                map.entry(k).or_default().push(i);
            }
        }
        Ok(links)
    }
    fn target(
        &self,
        t: &Tree,
        i: usize,
        b: &mut Budget,
    ) -> Result<(Option<usize>, ReferenceTarget)> {
        let link = unique(t.attr(i, "Self").and_then(|id| self.by_source.get(id)));
        let ReferenceTarget::Internal { node } = link else {
            return Ok((None, link));
        };
        let h = node.get() as usize;
        let mut destinations = vec![];
        for &p in &t.nodes[h].children {
            b.work(1)?;
            if t.name(p) == "Properties" {
                for &c in &t.nodes[p].children {
                    b.work(1)?;
                    if t.name(c) == "Destination" {
                        b.indexes(1)?;
                        destinations.push(c);
                    }
                }
            }
        }
        let target = match destinations.as_slice() {
            [d] => self.destination(t, h, *d, b)?,
            [] => missing("missing_destination"),
            _ => missing("ambiguous_destination"),
        };
        Ok((Some(h), target))
    }
    fn destination(&self, t: &Tree, h: usize, d: usize, b: &mut Budget) -> Result<ReferenceTarget> {
        let key = t.attr(h, "DestinationUniqueKey").unwrap_or("");
        match t.attr(d, "type") {
            Some("list") => {
                b.work(t.nodes[d].children.len())?;
                let Some(item) = t.child(d, "ListItem") else {
                    return Ok(missing("missing_external_file"));
                };
                let path = text(t, item, b)?;
                if path.starts_with("InDesign ClipboardScrap") {
                    return Ok(missing("clipboard_scrap"));
                }
                if path.is_empty() || key.is_empty() {
                    return Ok(missing("missing_external_file"));
                }
                Ok(ReferenceTarget::External {
                    href: file_href(&path, key, b)?,
                    destination: None,
                })
            }
            Some("object") => {
                let spelling = text(t, d, b)?;
                if spelling.is_empty() {
                    return Ok(missing("unknown_destination"));
                }
                if key.trim().is_empty() {
                    return Ok(missing("missing_target"));
                }
                let qualified = spelling.split_once('/');
                let i = match (
                    self.by_self.get(spelling.as_str()).map(Vec::as_slice),
                    self.by_key.get(key).map(Vec::as_slice),
                ) {
                    (Some([_, _, ..]), _) | (_, Some([_, _, ..])) => {
                        return Ok(missing("ambiguous_target"));
                    }
                    (Some([identity]), Some([keyed])) if identity == keyed => *identity,
                    (Some([_]), Some([_])) => return Ok(missing("wrong_destination")),
                    (None, Some([_])) if qualified.is_some() => {
                        return Ok(missing("wrong_destination"));
                    }
                    _ => return Ok(missing("missing_target")),
                };
                let kind = t.name(i);
                if qualified.is_some_and(|(prefix, _)| prefix != kind) {
                    return Ok(missing("wrong_destination"));
                }
                if kind == "HyperlinkExternalPageDestination" {
                    external_page_target(t, i, key, b)
                } else if kind == "HyperlinkURLDestination" {
                    let url = t.attr(i, "DestinationURL").unwrap_or("");
                    b.bytes(url.len())?;
                    let mut href = String::new();
                    for token in url.split([' ', '\t', '\r', '\n']).filter(|v| !v.is_empty()) {
                        if !href.is_empty() {
                            href.push(' ');
                        }
                        href.push_str(token);
                    }
                    if href.is_empty() {
                        return Ok(missing("missing_url"));
                    }
                    Ok(ReferenceTarget::External {
                        href,
                        destination: Some(safe(i)),
                    })
                } else {
                    Ok(internal(i))
                }
            }
            _ => Ok(missing("unknown_destination")),
        }
    }
}

pub(super) fn build(
    t: &Tree,
    relations: &[SourceRelation],
    b: &mut Budget,
) -> Result<ReferenceGraph> {
    let mut g = Builder {
        tree: t,
        graph: ReferenceGraph::default(),
        occurrences: BTreeMap::new(),
    };
    let links = Links::index(t, b)?;
    for i in 0..t.nodes.len() {
        match t.name(i) {
            "HyperlinkTextSource" | "CrossReferenceSource" | "HyperlinkPageItemSource" => {
                let (link, target) = links.target(t, i, b)?;
                g.edge(i, link, ReferenceUse::Hyperlink, target, None, b)?;
                if t.name(i) == "HyperlinkPageItemSource" {
                    let item = unique(
                        t.attr(i, "SourcePageItem")
                            .and_then(|id| links.items.get(id)),
                    );
                    g.edge(i, None, ReferenceUse::PageItem, item, None, b)?;
                }
            }
            "HyperlinkPageDestination" => {
                let page = unique(
                    t.attr(i, "DestinationPage")
                        .and_then(|id| t.ids.get(&("Page", id))),
                );
                g.edge(i, None, ReferenceUse::PageDestination, page, None, b)?;
            }
            name if destination_kind(name) => g.node(i, b)?,
            _ => (),
        }
    }
    for r in relations {
        if r.kind == RelationKind::PageReference
            && let Some(page) = r.target
        {
            g.edge(
                r.source.get() as usize,
                None,
                ReferenceUse::IndexSourcePage,
                ReferenceTarget::Internal { node: page },
                None,
                b,
            )?;
        }
    }
    notes::build(&mut g, relations, b)?;
    index::build(&mut g, b)?;
    Ok(g.graph)
}
