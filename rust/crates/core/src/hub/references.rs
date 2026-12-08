use super::*;

fn generated(prefix: &str, local: &str, b: &mut Budget) -> Result<String> {
    b.charge(prefix.len().saturating_add(local.len()))?;
    let mut id = String::from(prefix);
    id.extend(local.chars().filter(|&c| ::xml::common::is_name_char(c)));
    Ok(id)
}
fn value(kind: &'static str, source: SafeInteger, at: usize) -> HubReference {
    HubReference {
        use_source: source,
        attachment: None,
        content_runs: Vec::new(),
        source_node: source,
        placement: safe(at),
        name: kind,
        id: None,
        linkend: None,
        href: None,
        role: None,
        remap: None,
        number: None,
    }
}
fn copy(value: &str, b: &mut Budget) -> Result<String> {
    b.charge(value.len())?;
    Ok(value.into())
}

fn attach_link_text(
    elements: &mut [HubReference],
    sorted: &ResolvedSource,
    b: &mut Budget,
) -> Result<()> {
    let mut links = BTreeMap::<SafeInteger, Vec<usize>>::new();
    for (index, e) in elements.iter().enumerate() {
        if e.name == "link" && !matches!(e.remap, Some("EndnoteRange" | "EndnoteMarker")) {
            b.charge(64)?;
            links.entry(e.placement).or_default().push(index);
        }
    }
    if links.is_empty() {
        return Ok(());
    }
    for (p, para) in sorted.paragraphs.iter().enumerate() {
        for (r, run) in para.runs.iter().enumerate() {
            let mut context = Some(run.placement);
            while let Some(at) = context {
                b.charge(1)?;
                if let Some(indices) = links.get(&at) {
                    for &i in indices {
                        b.charge(32)?;
                        elements[i].content_runs.push(TaggedRunRef {
                            paragraph: safe(p),
                            run: safe(r),
                        });
                    }
                }
                context = sorted.ordered_nodes[at.get() as usize].parent;
            }
        }
    }
    Ok(())
}
fn note_only_superscripts(
    tagged: &TaggedDocument,
    sorted: &ResolvedSource,
    b: &mut Budget,
) -> Result<Vec<SafeInteger>> {
    // Inspect direct children of each candidate. Whitespace-only text is ignored by
    // the X063 predicate and stays in its original place when the wrapper is renamed.
    let mut candidates = BTreeMap::<SafeInteger, (bool, bool)>::new();
    for (i, n) in tagged.nodes.iter().enumerate() {
        if let Some(parent) = n.parent
            && let Some((has_note, other)) = candidates.get_mut(&parent)
        {
            if let Some(q) = &n.name {
                if q.namespace.is_none() && q.local == "Footnote" {
                    *has_note = true;
                } else {
                    *other = true;
                }
            } else if let Some(r) = n.run {
                let text =
                    &sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize].text;
                b.charge(text.len())?;
                *other |= !text.trim_matches([' ', '\n', '\t', '\r']).is_empty();
            }
        }
        if n.name.as_ref().is_some_and(|q| {
            q.local == "superscript"
                && q.namespace
                    .as_deref()
                    .is_none_or(|ns| ns == "http://docbook.org/ns/docbook")
        }) {
            b.charge(64)?;
            candidates.insert(safe(i), (false, false));
        }
    }
    Ok(candidates
        .into_iter()
        .filter_map(|(i, state)| (state == (true, false)).then_some(i))
        .collect())
}
pub(super) fn project(
    s: &Source,
    sorted: &ResolvedSource,
    tagged: &TaggedDocument,
    properties: &[HubPropertyNode],
    b: &mut Budget,
) -> Result<(HubReferences, Vec<Diagnostic>)> {
    let mut diagnostics = Vec::new();
    let g = &sorted.reference_graph;
    let mut out = HubReferences {
        note_only_superscripts: note_only_superscripts(tagged, sorted, b)?,
        ..HubReferences::default()
    };
    let mut uses = BTreeMap::<SafeInteger, Vec<&ReferenceEdge>>::new();
    let mut objects = BTreeMap::<SafeInteger, Vec<SafeInteger>>::new();
    let mut pages = BTreeMap::new();
    for edge in &g.edges {
        b.charge(96)?;
        uses.entry(edge.source).or_default().push(edge);
        if let ReferenceTarget::Internal { node } = edge.target {
            if edge.usage == ReferenceUse::PageItem {
                objects.entry(node).or_default().push(edge.source);
            }
            if edge.usage == ReferenceUse::PageDestination {
                pages.insert(edge.source, node);
            }
        }
    }
    let mut anchor_receivers = BTreeMap::new();
    let mut item_receivers = BTreeMap::new();
    let mut next = BTreeMap::new();
    let has_receivers = !objects.is_empty()
        || g.nodes.values().any(|n| {
            matches!(
                n.kind.as_str(),
                "EndnoteRange" | "ParagraphDestination" | "HyperlinkTextDestination"
            )
        });
    if has_receivers {
        for (index, n) in tagged.nodes.iter().enumerate().rev() {
            let Some(parent) = n.parent else { continue };
            if let Some(at) = n.placement {
                if n.name.as_ref().is_some_and(|q| {
                    (q.namespace.is_none()
                        && matches!(
                            q.local.as_str(),
                            "ParagraphDestination" | "HyperlinkTextDestination"
                        ))
                        || (q.namespace.as_deref() == Some(IDML)
                            && q.local == "genAnchor"
                            && n.attributes
                                .get("role")
                                .is_some_and(|role| role == "hub:endnote"))
                }) {
                    b.charge(64)?;
                    anchor_receivers.insert(
                        at,
                        TaggedAttachment {
                            parent,
                            before: next.get(&parent).copied(),
                        },
                    );
                }
                if n.origin == TagOrigin::Native
                    && n.source_node.is_some_and(|src| objects.contains_key(&src))
                {
                    b.charge(64)?;
                    item_receivers.insert(
                        at,
                        TaggedAttachment {
                            parent,
                            before: Some(safe(index)),
                        },
                    );
                }
            }
            b.charge(1)?;
            if next.insert(parent, safe(index)).is_none() {
                b.charge(48)?;
            }
        }
    }
    let mut numbers = BTreeMap::<SafeInteger, Option<i64>>::new();
    let mut backlinks = Vec::new();
    let mut position = 0i64;
    let mut markers = PageMarkers::new(sorted, tagged, properties, b)?;
    for (at, p) in sorted.ordered_nodes.iter().enumerate() {
        let src = p.node;
        let i = src.get() as usize;
        let attr = |key| s.attr(i, key).unwrap_or("");
        let mut anchor = value("anchor", src, at);
        match s.name(i) {
            "EndnoteRange" => {
                anchor.id = Some(generated("id_en-", attr("Self"), b)?);
                anchor.role = Some("hub:endnote");
                anchor.attachment = anchor_receivers.get(&safe(at)).copied();
            }
            "ParagraphDestination" | "HyperlinkTextDestination" => {
                anchor.id = Some(generated("id_DUK_", attr("DestinationUniqueKey"), b)?);
                anchor.attachment = anchor_receivers.get(&safe(at)).copied();
            }
            "Note" | "CharacterStyleRange" | "HiddenText" => {
                anchor.id = markers.at(src, at, b)?;
            }
            _ => (),
        }
        if anchor.id.is_some() {
            b.charge(160)?;
            out.elements.push(anchor);
        }
        if s.name(i) == "Footnote"
            || s.name(i) == "Note" && out.elements.last().is_none_or(|e| e.placement != safe(at))
        {
            b.charge(160)?;
            out.elements.push(value(
                if s.name(i) == "Footnote" {
                    "footnote"
                } else {
                    "note"
                },
                src,
                at,
            ));
        }
        for context in std::iter::once(src).chain(objects.get(&src).into_iter().flatten().copied())
        {
            let Some(edges) = uses.get(&context) else {
                continue;
            };
            for &edge in edges {
                b.charge(1)?;
                let mut link = value("link", src, at);
                match edge.usage {
                    ReferenceUse::EndnoteCall => {
                        position += 1;
                        link.number = if g.restart_endnotes {
                            edge.per_story_number
                        } else {
                            edge.per_story_number.map(|_| position)
                        };
                        link.id = Some(generated("id_endnoteAnchor-", attr("Self"), b)?);
                        link.remap = Some("EndnoteRange");
                        if let ReferenceTarget::Internal { node } = edge.target {
                            link.linkend = Some(generated(
                                "id_en-",
                                s.attr(node.get() as usize, "Self").unwrap_or(""),
                                b,
                            )?);
                        }
                        b.charge(48)?;
                        numbers.insert(src, link.number);
                    }
                    ReferenceUse::EndnoteBacklink => {
                        link.remap = Some("EndnoteMarker");
                        if let ReferenceTarget::Internal { node } = edge.target {
                            link.linkend = Some(generated(
                                "id_endnoteAnchor-",
                                s.attr(node.get() as usize, "Self").unwrap_or(""),
                                b,
                            )?);
                            b.charge(32)?;
                            backlinks.push((out.elements.len(), node));
                        }
                    }
                    ReferenceUse::IndexPlacement => continue,
                    ReferenceUse::Hyperlink => {
                        link.use_source = context;
                        if context != src {
                            link.attachment = item_receivers.get(&safe(at)).copied();
                        }
                        let source = context.get() as usize;
                        if s.attr(source, "Hidden") == Some("true")
                            || (s.name(source) == "HyperlinkPageItemSource" && context == src)
                        {
                            continue;
                        }
                        match &edge.target {
                            ReferenceTarget::Internal { node } => {
                                let dest = node.get() as usize;
                                link.remap = match s.name(dest) {
                                    "ParagraphDestination" => Some("ParagraphDestination"),
                                    "HyperlinkTextDestination" => Some("HyperlinkTextDestination"),
                                    "HyperlinkPageDestination" => Some("HyperlinkPageDestination"),
                                    _ => continue,
                                };
                                if let Some(page) = pages.get(node) {
                                    link.linkend = Some(generated(
                                        "id_page_",
                                        s.attr(page.get() as usize, "Name").unwrap_or(""),
                                        b,
                                    )?);
                                } else if s.name(dest) != "HyperlinkPageDestination" {
                                    link.linkend = Some(generated(
                                        "id_DUK_",
                                        s.attr(dest, "DestinationUniqueKey").unwrap_or(""),
                                        b,
                                    )?);
                                }
                            }
                            ReferenceTarget::External { href, destination } => {
                                link.href = Some(copy(href, b)?);
                                if destination.is_none() {
                                    link.role = Some("same-work-external");
                                    link.remap = Some("ExternalHyperlinkTextDestination");
                                }
                            }
                            ReferenceTarget::Unresolved {
                                reason: "clipboard_scrap",
                            } => {
                                link.href = Some(String::new());
                                link.remap = Some("InDesignClipboardScrap");
                            }
                            ReferenceTarget::Unresolved { .. } => continue,
                        }
                    }
                    _ => continue,
                }
                b.charge(160)?;
                out.elements.push(link);
            }
        }
    }
    for (at, call) in backlinks {
        out.elements[at].number = numbers.get(&call).copied().flatten();
    }
    attach_link_text(&mut out.elements, sorted, b)?;
    out.index_terms = index_terms(s, sorted, false, b)?;
    let mut ids = BTreeSet::new();
    for id in out
        .elements
        .iter()
        .filter_map(|e| e.id.as_ref())
        .chain(out.index_terms.iter().map(|t| &t.id))
    {
        b.charge(48 + id.len())?;
        if !ids.insert(id) {
            return Err(EngineError::new(
                "duplicate_reference_id",
                "hub",
                "Generated Hub IDs collide",
            ));
        }
    }
    let links = out
        .elements
        .iter()
        .filter_map(|e| Some((e.source_node, e.linkend.as_ref()?)));
    let cross_refs = out
        .index_terms
        .iter()
        .flat_map(|t| &t.cross_references)
        .filter_map(|e| Some((e.source_node, e.linkend.as_ref()?)));
    for (source, linkend) in links.chain(cross_refs) {
        b.charge(linkend.len())?;
        if !ids.contains(linkend) {
            let node = &g.nodes[&source];
            b.charge(256 + node.source.part.len())?;
            diagnostics.push(Diagnostic {
                code: "unplaced_reference_target".into(),
                severity: Severity::Warning,
                phase: "hub".into(),
                message: "Reference target has no matching Hub anchor in the selected placements"
                    .into(),
                part: Some(node.source.part.clone()),
                locator: Some(node.source.locator),
            });
        }
    }
    Ok((out, diagnostics))
}
struct PageMarkers<'a> {
    notes: BTreeMap<SafeInteger, &'a str>,
    counts: BTreeMap<&'a str, usize>,
    hidden: BTreeMap<usize, String>,
}
impl<'a> PageMarkers<'a> {
    fn new(
        sorted: &'a ResolvedSource,
        tagged: &TaggedDocument,
        properties: &[HubPropertyNode],
        b: &mut Budget,
    ) -> Result<Self> {
        let mut notes = BTreeMap::new();
        for relation in &sorted.relations {
            if relation.kind == RelationKind::PaginationNote
                && let Some(value) = relation.value.as_deref()
            {
                b.charge(64)?;
                notes.insert(relation.source, value);
            }
        }
        let mut starts = false;
        let mut ends = false;
        for p in &sorted.ordered_nodes {
            if let Some(&value) = notes.get(&p.node) {
                b.charge(value.len())?;
                starts |= value.contains("PageStart") || value.contains("CellPage");
                ends |= value.contains("PageEnd");
            }
        }
        let hidden = hidden_page_anchors(sorted, tagged, properties, (starts, ends), b)?;
        Ok(Self {
            notes,
            counts: BTreeMap::new(),
            hidden,
        })
    }
    fn at(&mut self, node: SafeInteger, at: usize, b: &mut Budget) -> Result<Option<String>> {
        if let Some(id) = self.hidden.remove(&at) {
            return Ok(Some(id));
        }
        let Some(&value) = self.notes.get(&node) else {
            return Ok(None);
        };
        b.charge(value.len())?;
        let end = value.contains("PageEnd");
        if !end && !value.contains("PageStart") && !value.contains("CellPage") {
            return Ok(None);
        }
        b.charge(80 + value.len())?;
        let count = self.counts.entry(value).or_default();
        *count += 1;
        let prefix = if end {
            "pageend"
        } else if value.trim_start().starts_with("CellPage") {
            "cellpage"
        } else {
            "page"
        };
        let mut id = format!(
            "{prefix}_{}",
            value.rsplit('_').next().unwrap_or(value).trim()
        );
        if *count > 1 {
            use std::fmt::Write as _;
            write!(id, "_{count}").unwrap();
        }
        Ok(Some(id))
    }
}

// GenerateHubformat tests the first emitted @condition in the HiddenText
// subtree. IndexTerms instead tests all raw AppliedConditions by substring.
fn hidden_page_anchors(
    sorted: &ResolvedSource,
    tagged: &TaggedDocument,
    properties: &[HubPropertyNode],
    (note_starts, note_ends): (bool, bool),
    b: &mut Budget,
) -> Result<BTreeMap<usize, String>> {
    let mut result = BTreeMap::new();
    if (note_starts && note_ends)
        || !properties.iter().any(|n| {
            n.properties
                .attributes
                .get("condition")
                .is_some_and(|c| matches!(c.as_str(), "PageStart" | "PageEnd"))
        })
    {
        return Ok(result);
    }
    #[derive(Default)]
    struct Hidden<'a> {
        condition: Option<&'a str>,
        text: String,
    }
    let mut hidden = BTreeMap::<usize, Hidden>::new();
    b.charge(tagged.nodes.len().saturating_mul(16))?;
    let mut owner = Vec::with_capacity(tagged.nodes.len());
    for property in properties {
        let idx = property.tagged_node.get() as usize;
        let n = &tagged.nodes[idx];
        let parent = n.parent.and_then(|p| owner[p.get() as usize]);
        let container = if n.origin == TagOrigin::Native
            && n.placement.is_some()
            && n.name
                .as_ref()
                .is_some_and(|q| q.namespace.is_none() && q.local == "HiddenText")
        {
            b.charge(96)?;
            hidden.insert(idx, Hidden::default());
            Some(idx)
        } else {
            parent
        };
        owner.push(container);
        let condition = property
            .properties
            .attributes
            .get("condition")
            .map(String::as_str);
        let text = n.run.map(|r| {
            sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize]
                .text
                .as_str()
        });
        if condition.is_none() && text.is_none() {
            continue;
        }
        let mut at = container;
        while let Some(i) = at {
            b.charge(1)?;
            let item = hidden.get_mut(&i).unwrap();
            if item.condition.is_none() {
                item.condition = condition;
            }
            if let Some(value) = text {
                b.charge(value.len())?;
                item.text.push_str(value);
            }
            at = tagged.nodes[i].parent.and_then(|p| owner[p.get() as usize]);
        }
    }
    let mut counts = BTreeMap::<String, usize>::new();
    for (at, item) in hidden {
        b.charge(96 + item.text.len().saturating_mul(2))?;
        let mut normalized = String::new();
        for token in item
            .text
            .split([' ', '\n', '\r', '\t'])
            .filter(|s| !s.is_empty())
        {
            if !normalized.is_empty() {
                normalized.push(' ');
            }
            normalized.push_str(token);
        }
        let cell = normalized.starts_with("CellPage");
        let pos = counts.entry(normalized).or_default();
        *pos += 1;
        let suffix = item
            .text
            .rsplit_once('_')
            .map(|(_, s)| s)
            .filter(|s| !s.is_empty());
        let mut id = match item.condition {
            Some("PageStart") if !note_starts => format!(
                "{}_{}",
                if cell { "cellpage" } else { "page" },
                suffix.unwrap_or(&item.text)
            ),
            Some("PageEnd") if !note_ends => {
                suffix.map_or_else(|| item.text.clone(), |s| format!("pageend_{s}"))
            }
            _ => continue,
        };
        if *pos > 1 {
            use std::fmt::Write as _;
            write!(id, "_{pos}").unwrap();
        }
        b.charge(48)?;
        result.insert(tagged.nodes[at].placement.unwrap().get() as usize, id);
    }
    Ok(result)
}
pub(super) fn index_terms(
    s: &Source,
    sorted: &ResolvedSource,
    header: bool,
    b: &mut Budget,
) -> Result<Vec<HubIndexTerm>> {
    if sorted.reference_graph.topics.is_empty() {
        return Ok(vec![]);
    }
    let mut topics = Topics::new(s, sorted, b)?;
    let mut placements = BTreeMap::<_, Vec<_>>::new();
    for edge in &sorted.reference_graph.edges {
        if edge.usage == ReferenceUse::IndexPlacement
            && let ReferenceTarget::Internal { node } = edge.target
        {
            b.charge(64)?;
            placements.entry(edge.source).or_default().push(node);
        }
    }
    for (at, placement) in sorted.ordered_nodes.iter().enumerate() {
        if let Some(targets) = placements.get(&placement.node) {
            for &target in targets {
                topics.placed(placement.node, at, target, b)?;
            }
        }
    }
    topics.finish(header, b)
}
struct Topics<'a> {
    source: &'a Source<'a>,
    graph: &'a ReferenceGraph,
    by_node: BTreeMap<SafeInteger, &'a IndexTopic>,
    cross: BTreeMap<SafeInteger, Vec<&'a ReferenceEdge>>,
    source_pages: BTreeMap<SafeInteger, SafeInteger>,
    styles: BTreeMap<&'a str, &'a str>,
    style_roles: BTreeMap<&'a str, Option<&'static str>>,
    markers: BTreeMap<usize, &'a IndexPageMarker>,
    header_starts_group: bool,
    children: BTreeSet<SafeInteger>,
    referenced: BTreeSet<&'a str>,
    terms: Vec<HubIndexTerm>,
}
impl<'a> Topics<'a> {
    fn new(s: &'a Source<'a>, sorted: &'a ResolvedSource, b: &mut Budget) -> Result<Self> {
        let g = &sorted.reference_graph;
        let mut v = Self {
            source: s,
            graph: g,
            by_node: BTreeMap::new(),
            cross: BTreeMap::new(),
            source_pages: BTreeMap::new(),
            styles: BTreeMap::new(),
            style_roles: BTreeMap::new(),
            markers: BTreeMap::new(),
            header_starts_group: true,
            children: BTreeSet::new(),
            referenced: BTreeSet::new(),
            terms: vec![],
        };
        for topic in &g.topics {
            b.charge(96)?;
            v.by_node.insert(topic.node, topic);
            if !topic.name.trim().is_empty()
                && let Some(p) = topic.parent
            {
                v.children.insert(p);
            }
        }
        for e in &g.edges {
            if matches!(e.usage, ReferenceUse::See | ReferenceUse::SeeAlso)
                && let Some(owner) = e.owner
            {
                b.charge(64)?;
                v.cross.entry(owner).or_default().push(e);
            }
        }
        for r in &sorted.relations {
            if r.kind == RelationKind::PageReference
                && let Some(p) = r.target
            {
                b.charge(48)?;
                v.source_pages.insert(r.source, p);
            }
        }
        let mut markers = BTreeMap::new();
        for marker in &g.page_markers {
            b.charge(48)?;
            markers.insert(marker.owner, marker);
        }
        // The sorted hyper metadata container precedes the index header. A
        // final pagestart occupies the first slot in that extraction group.
        for &child in s.children.first().into_iter().flatten() {
            if let Some(m) = markers.get(&safe(child)) {
                v.header_starts_group = m.end;
            }
        }
        for (at, p) in sorted.ordered_nodes.iter().enumerate() {
            if let Some(&marker) = markers.get(&p.node) {
                b.charge(48)?;
                v.markers.insert(at, marker);
            }
            if s.name(p.node.get() as usize) == "PageReference"
                && let Some(id) = s.attr(p.node.get() as usize, "ReferencedTopic")
            {
                b.charge(32 + id.len())?;
                v.referenced.insert(id);
            }
        }
        if !g.topics.is_empty() {
            for i in 0..s.xml.len() {
                if s.name(i) == "CharacterStyle"
                    && let (Some(id), Some(style)) = (s.attr(i, "Self"), s.attr(i, "FontStyle"))
                {
                    b.charge(48)?;
                    v.styles.insert(id, style);
                }
            }
        }
        Ok(v)
    }
    fn term(
        &mut self,
        source: SafeInteger,
        p: Option<usize>,
        topic: SafeInteger,
        b: &mut Budget,
    ) -> Result<HubIndexTerm> {
        let mut levels = vec![];
        let mut current = Some(topic);
        while let Some(j) = current {
            b.charge(16)?;
            levels.push(j);
            current = self.by_node[&j].parent;
        }
        if levels.len() > 10 {
            return Err(EngineError::new(
                "index_depth",
                "hub",
                "Index exceeds ten compatibility levels",
            ));
        }
        levels.reverse();
        b.charge(256)?;
        let id = generated("ie_", &self.graph.nodes[&source].identity, b)?;
        let role = if let Some((key, &style)) = self
            .source
            .attr(source.get() as usize, "PageNumberStyleOverride")
            .and_then(|key| self.styles.get_key_value(key))
        {
            if let Some(role) = self.style_roles.get(key) {
                *role
            } else {
                b.charge(64 + style.len().saturating_mul(2))?;
                let role = if style.contains("Bold") {
                    Some("hub:pagenum-bold")
                } else if style.contains("Italic") {
                    Some("hub:pagenum-italic")
                } else {
                    None
                };
                self.style_roles.insert(key, role);
                role
            }
        } else {
            None
        };
        Ok(HubIndexTerm {
            source_node: source,
            placement: p.map(safe),
            id,
            levels,
            source_page: self.source_pages.get(&source).copied(),
            page_number_role: role,
            page_number: None,
            page_number_source: None,
            cross_references: vec![],
        })
    }
    fn placed(
        &mut self,
        src: SafeInteger,
        at: usize,
        topic: SafeInteger,
        b: &mut Budget,
    ) -> Result<()> {
        let term = self.term(src, Some(at), topic, b)?;
        self.terms.push(term);
        Ok(())
    }
    fn paginate(&mut self, b: &mut Budget) -> Result<()> {
        // Terms arrive in body order followed by the unplaced header terms.
        // Extraction visits the header first, then terms and markers in placement order.
        let mut pending = Vec::new();
        let mut placed = BTreeMap::new();
        for (i, term) in self.terms.iter().enumerate() {
            b.charge(48)?;
            if let Some(at) = term.placement {
                placed.insert(at.get() as usize, i);
            } else {
                pending.push(i);
            }
        }
        let mut first = self.header_starts_group && pending.is_empty();
        let mut free = None;
        let mut markers = self.markers.iter().peekable();
        for (at, i) in placed
            .into_iter()
            .map(|(at, i)| (at, Some(i)))
            .chain(std::iter::once((usize::MAX, None)))
        {
            while let Some((&pos, &marker)) = markers.peek().copied() {
                if pos > at {
                    break;
                }
                markers.next();
                if marker.end {
                    let value = free.unwrap_or((marker.owner, marker.number.as_str()));
                    for idx in pending.drain(..) {
                        let t = &mut self.terms[idx];
                        t.page_number_source = Some(value.0);
                        t.page_number = Some(copy(value.1, b)?);
                    }
                    first = true;
                    free = None;
                } else {
                    first = false;
                }
            }
            if let Some(i) = i {
                let term = &self.terms[i];
                if first
                    && term.levels.len() == 1
                    && let Some(page) = term.source_page
                    && let Some(name) = self
                        .source
                        .attr(page.get() as usize, "Name")
                        .filter(|s| !s.is_empty())
                {
                    free = Some((page, name));
                }
                first = false;
                pending.push(i);
            }
        }
        if let Some((source, number)) = free {
            for i in pending {
                self.terms[i].page_number_source = Some(source);
                self.terms[i].page_number = Some(copy(number, b)?);
            }
        }
        Ok(())
    }
    fn finish(mut self, header: bool, b: &mut Budget) -> Result<Vec<HubIndexTerm>> {
        for t in self.graph.topics.iter() {
            let raw = self.source.attr(t.node.get() as usize, "Self");
            if !self.cross.contains_key(&t.node)
                && (self.children.contains(&t.node)
                    || raw.is_some_and(|id| self.referenced.contains(id)))
            {
                continue;
            }
            let term = self.term(t.node, None, t.node, b)?;
            self.terms.push(term);
        }
        self.paginate(b)?;
        let mut targets = BTreeMap::new();
        for term in &self.terms {
            if term.placement.is_some() {
                b.charge(48)?;
                targets
                    .entry(*term.levels.last().unwrap())
                    .or_insert(term.source_node);
            }
        }
        // IndexTerms-extract emits the unplaced topic copies from the index header
        // before the placed copies. The See grouping tests @page-reference on its
        // first matching topic. SeeAlso selects the first available placement attribute.
        let mut unplaced = BTreeSet::new();
        for term in self.terms.iter().filter(|t| t.placement.is_none()) {
            b.charge(term.levels.len().saturating_mul(32))?;
            unplaced.extend(term.levels.iter().copied());
        }
        // Extraction emits header copies before placed topics. For each signature
        // X041 sorts page-reference keys (the literal "~" denotes an unplaced
        // term). Only the first group keeps its own see/seealso children.
        let mut grouped = BTreeMap::<Vec<&str>, BTreeMap<&str, (usize, Vec<SafeInteger>)>>::new();
        for (i, term) in self.terms.iter().enumerate() {
            let mut signature = Vec::new();
            for level in &term.levels {
                let label = &self.by_node[level].name;
                b.charge(32 + label.len())?;
                signature.push(label.as_str());
            }
            let page = term
                .placement
                .and_then(|_| self.source.attr(term.source_node.get() as usize, "Self"))
                .unwrap_or("~");
            b.charge(128 + page.len())?;
            let (_, owners) = grouped
                .entry(signature)
                .or_default()
                .entry(page)
                .or_insert_with(|| (i, vec![]));
            owners.push(*term.levels.last().unwrap());
        }
        // Header signatures are encountered in the extracted index tree first, then in placement order.
        let mut header_order = BTreeMap::new();
        if header {
            for term in self
                .terms
                .iter()
                .filter(|t| t.placement.is_none())
                .chain(self.terms.iter().filter(|t| t.placement.is_some()))
            {
                b.charge(96 + 32 * term.levels.len())?;
                let signature: Vec<_> = term
                    .levels
                    .iter()
                    .map(|level| self.by_node[level].name.as_str())
                    .collect();
                let next = header_order.len();
                header_order.entry(signature).or_insert(next);
            }
        }
        let mut ranks = BTreeMap::new();
        let mut keep = BTreeSet::new();
        for (signature, pages) in &grouped {
            for (position, (_, (i, owners))) in pages.iter().enumerate() {
                let term = &mut self.terms[*i];
                if position > 0
                    && term.placement.is_none()
                    && owners
                        .iter()
                        .filter_map(|o| self.cross.get(o))
                        .flatten()
                        .any(|e| e.usage == ReferenceUse::SeeAlso)
                {
                    continue;
                }
                b.charge(48)?;
                keep.insert(*i);
                if header {
                    b.charge(64)?;
                    ranks.insert(term.source_node, (header_order[signature], position));
                }
                if position > 0 {
                    continue;
                }
                for edge in owners.iter().filter_map(|o| self.cross.get(o)).flatten() {
                    b.charge(128)?;
                    let target = match edge.target {
                        ReferenceTarget::Internal { node } => Some(node),
                        _ => None,
                    };
                    let text = if edge.usage == ReferenceUse::SeeAlso {
                        let Some(label) = self.graph.index_labels.get(&edge.source) else {
                            continue;
                        };
                        copy(label, b)?
                    } else if let Some(node) = target {
                        let mut labels = vec![];
                        let mut cur = Some(node);
                        while let Some(id) = cur {
                            let level = self.by_node[&id];
                            b.charge(24 + level.name.len())?;
                            labels.push(level.name.as_str());
                            cur = level.parent;
                        }
                        labels.reverse();
                        labels.join(", ")
                    } else {
                        continue;
                    };
                    let linkend = target
                        .filter(|n| edge.usage == ReferenceUse::SeeAlso || !unplaced.contains(n))
                        .and_then(|n| targets.get(&n))
                        .map(|src| generated("ie_", &self.graph.nodes[src].identity, b))
                        .transpose()?;
                    term.cross_references.push(HubIndexCrossReference {
                        text,
                        source_node: edge.source,
                        usage: edge.usage,
                        target_topic: target,
                        linkend,
                    });
                }
            }
        }
        let result = self
            .terms
            .into_iter()
            .enumerate()
            .filter_map(|(i, t)| keep.contains(&i).then_some(t));
        let mut split = Vec::new();
        for mut term in result {
            let mut duplicate = BTreeSet::new();
            let mut see = vec![];
            let mut also = vec![];
            for cross in std::mem::take(&mut term.cross_references) {
                b.charge(96 + cross.text.len())?;
                if duplicate.insert((cross.usage == ReferenceUse::See, cross.text.clone())) {
                    if cross.usage == ReferenceUse::See {
                        see.push(cross);
                    } else {
                        also.push(cross);
                    }
                }
            }
            term.cross_references = also;
            if see.len() > 1 {
                let charge = term.cross_references.iter().fold(
                    256 + term.id.len()
                        + term.page_number.as_ref().map_or(0, String::len)
                        + term.levels.len() * 16,
                    |acc, c| {
                        acc.saturating_add(
                            128 + c.text.len() + c.linkend.as_ref().map_or(0, String::len),
                        )
                    },
                );
                for (i, cross) in see.into_iter().enumerate() {
                    b.charge(charge)?;
                    let mut single = term.clone();
                    if i > 0 {
                        use std::fmt::Write as _;
                        write!(single.id, "__see{}", i + 1).unwrap();
                    }
                    single.cross_references.push(cross);
                    split.push(single);
                }
            } else {
                term.cross_references.extend(see);
                split.push(term);
            }
        }
        if header {
            split.sort_by_key(|term| ranks[&term.source_node]);
        }
        Ok(split)
    }
}
