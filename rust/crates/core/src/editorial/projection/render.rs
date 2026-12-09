//! Construct the complete document from retained native occurrences, without an intermediate writer document.
use super::*;
use serde_json::{Value, json};
mod inline;
mod structures;
pub(super) fn tag(t: &str, c: Value) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("t".into(), t.into());
    obj.insert("c".into(), c);
    Value::Object(obj)
}
fn leaf(t: &str) -> Value {
    json!({"t":t})
}
macro_rules! tuple {($($v:expr),* $(,)?)=>{Value::Array(vec![$(Value::from($v)),*])}}
use tuple;
fn attr() -> Value {
    tuple!("", tuple!(), tuple!())
}
fn arr(v: Vec<Value>) -> Value {
    Value::Array(v)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Scope {
    Root,
    Body(SafeInteger),
    Caption(SafeInteger, SafeInteger),
}
#[derive(Clone, Copy)]
enum Entry {
    Para(usize),
    CaptionRuns(usize, usize, usize),
    List(usize),
    Definition(usize),
    Table(usize, SafeInteger),
    Figure(SafeInteger),
    Math(usize),
}
pub(super) struct Renderer<'a> {
    s: Source<'a>,
    m: &'a MappedDocument,
    e: &'a EditorialDocument,
    prep: &'a Prepared,
    resources: &'a [ProjectionResource],
    math: &'a [MathSupplement],
    order: Vec<usize>,
    left: u64,
    entries: BTreeMap<Scope, Vec<(SafeInteger, Entry)>>,
    markers: BTreeMap<usize, &'a ListMarker>,
    tables: BTreeMap<SafeInteger, usize>,
    figures: BTreeMap<SafeInteger, Vec<usize>>,
    internal_targets: BTreeSet<SafeInteger>,
    item_links: BTreeMap<SafeInteger, SafeInteger>,
    edges: BTreeMap<SafeInteger, &'a ReferenceEdge>,
    caption_runs: BTreeSet<(usize, usize)>,
    definitions: BTreeMap<usize, Vec<usize>>,
    mapped_by_ed: BTreeMap<SafeInteger, usize>,
    note_kinds: BTreeMap<SafeInteger, NoteKind>,
    active: BTreeSet<Scope>,
    visited: BTreeSet<Scope>,
    math_by_field: BTreeMap<SafeInteger, usize>,
    wmf: BTreeMap<SafeInteger, usize>,
}
impl<'a> Renderer<'a> {
    pub fn new(
        s: Source<'a>,
        m: &'a MappedDocument,
        e: &'a EditorialDocument,
        prep: &'a Prepared,
        resources: &'a [ProjectionResource],
        math: &'a [MathSupplement],
        order: Vec<usize>,
        mut left: u64,
    ) -> Result<Self> {
        spend(
            &mut left,
            (m.paragraphs.len()
                + e.resolved.tables.len()
                + e.resolved.reference_graph.edges.len()
                + e.styles.len()
                + resources.len()
                + prep.lists.markers.len())
            .saturating_mul(256),
        )?;
        let mut r = Self {
            s,
            m,
            e,
            prep,
            resources,
            math,
            order,
            left,
            entries: BTreeMap::new(),
            markers: prep
                .lists
                .markers
                .iter()
                .map(|x| (idx(x.paragraph), x))
                .collect(),
            tables: e
                .resolved
                .tables
                .iter()
                .enumerate()
                .map(|(i, t)| (t.primary.source, i))
                .collect(),
            figures: BTreeMap::new(),
            internal_targets: BTreeSet::new(),
            item_links: BTreeMap::new(),
            edges: BTreeMap::new(),
            caption_runs: BTreeSet::new(),
            definitions: BTreeMap::new(),
            mapped_by_ed: m
                .paragraphs
                .iter()
                .enumerate()
                .map(|(i, p)| (p.paragraph, i))
                .collect(),
            note_kinds: e
                .resolved
                .reference_graph
                .notes
                .iter()
                .map(|n| (n.node, n.kind))
                .collect(),
            active: BTreeSet::new(),
            visited: BTreeSet::new(),
            math_by_field: BTreeMap::new(),
            wmf: BTreeMap::new(),
        };
        for edge in &e.resolved.reference_graph.edges {
            if edge.usage == ReferenceUse::PageItem {
                if let ReferenceTarget::Internal { node } = edge.target {
                    if r.item_links.insert(node, edge.source).is_some() {
                        return Err(invalid("Ambiguous page-item hyperlink source"));
                    }
                }
            } else if matches!(
                edge.usage,
                ReferenceUse::Hyperlink
                    | ReferenceUse::FootnoteCall
                    | ReferenceUse::EndnoteCall
                    | ReferenceUse::PageDestination
            ) {
                r.edges.insert(edge.source, edge);
            }
        }
        let mut attached = BTreeSet::new();
        let mut assigned = BTreeSet::new();
        for p in &m.paragraphs {
            for run in &p.runs {
                let run = &e.paragraphs[idx(p.paragraph)].runs[idx(run.run)];
                if run.kind == RunKind::Object {
                    attached.insert(run.placement);
                }
            }
            assigned.extend(p.math_fields.iter().copied());
        }
        for (i, req) in prep.public.math_requests.iter().enumerate() {
            let o = &req.occurrence;
            if let Some(field) = o.resolved_field {
                r.math_by_field.insert(field, i);
                if assigned.contains(&field) {
                    continue;
                }
            } else {
                r.wmf.insert(o.owner, i);
                if attached.contains(&o.owner) {
                    continue;
                }
            }
            let scope = r.scope(o.owner, None);
            r.push(scope, o.boundary, Entry::Math(i));
        }
        for (i, v) in resources.iter().enumerate() {
            let shape = r.s.anchor(v.placement, v.shape_node).ok_or_else(|| {
                at(
                    "missing_media_shape",
                    "Missing placed media owner",
                    &v.source,
                )
            })?;
            let first = !r.figures.contains_key(&shape);
            r.figures.entry(shape).or_default().push(i);
            if first && !attached.contains(&shape) {
                let scope = r.scope(shape, None);
                r.push(scope, shape, Entry::Figure(shape));
            }
        }
        for (i, t) in e.resolved.tables.iter().enumerate() {
            for &pos in r.s.occurrences.get(&t.primary.source).into_iter().flatten() {
                if m.selected_placements.binary_search(&pos).is_ok() && !attached.contains(&pos) {
                    let scope = r.scope(pos, None);
                    r.entries
                        .entry(scope)
                        .or_default()
                        .push((pos, Entry::Table(i, pos)));
                }
            }
        }
        let mut grouped = BTreeSet::new();
        for (i, list) in prep.lists.lists.iter().enumerate() {
            for block in list.items.iter().flatten() {
                if let ListBlock::Paragraph(p) = block {
                    grouped.insert(idx(*p));
                }
            }
            if list.parent.is_none() {
                let Some(ListBlock::Paragraph(first)) = list.items.first().and_then(|i| i.first())
                else {
                    return Err(invalid("Empty list root"));
                };
                let (scope, pos) = r.paragraph_position(idx(*first));
                r.push(scope, pos, Entry::List(i));
            }
        }
        for rel in &prep.public.target.definitions {
            if rel.editorial != m.editorial || rel.definitions.is_empty() {
                return Err(invalid("Invalid definition relation or generation"));
            }
            let term = r.lookup(rel.term)?;
            let (scope, pos) = r.paragraph_position(term);
            let Some(rule) = r.rule(term) else {
                return Err(r.error(term, "Missing definition term mapping"));
            };
            let MappingTarget::DefinitionList {
                term_role,
                definition_role,
            } = &rule.target
            else {
                return Err(r.error(term, "Expected a mapped definition term"));
            };
            if !rule.roles.contains(term_role) || !grouped.insert(term) {
                return Err(r.error(term, "Ambiguous or unqualified definition term"));
            }
            let mut defs = vec![];
            let mut last = term;
            for &id in &rel.definitions {
                let i = r.lookup(id)?;
                if i <= last
                    || r.paragraph_position(i).0 != scope
                    || r.native_container(i) != r.native_container(term)
                    || (last + 1..i).any(|j| {
                        r.paragraph_position(j).0 == scope
                            && r.native_container(j) == r.native_container(term)
                    })
                    || !r.rule(i).is_some_and(|x| x.roles.contains(definition_role))
                    || !grouped.insert(i)
                {
                    return Err(r.error(i, "Invalid definition paragraph relationship"));
                }
                last = i;
                defs.push(i);
            }
            r.definitions.insert(term, defs);
            r.push(scope, pos, Entry::Definition(term));
        }
        // A native outer style range can own bare caption runs as well as its anchored shape.
        // Divide that run sequence using the physical caption identity retained by the media/table.
        let captions: BTreeSet<_> = prep
            .public
            .resources
            .iter()
            .filter_map(|v| v.caption_node)
            .chain(e.resolved.tables.iter().filter_map(|t| t.caption))
            .collect();
        for (i, mp) in m.paragraphs.iter().enumerate() {
            let ep = &e.paragraphs[idx(mp.paragraph)];
            let mut current = None;
            for (j, mr) in mp.runs.iter().enumerate() {
                let run = &ep.runs[idx(mr.run)];
                let nested =
                    r.s.physical_parents(run.source_node)
                        .find(|n| captions.contains(n))
                        .filter(|c| Some(*c) != ep.caption_node)
                        .map(|c| r.scope(run.placement, Some(c)));
                if nested != current.map(|(scope, _, _)| scope) {
                    if let Some((scope, first, pos)) = current.take() {
                        r.push(scope, pos, Entry::CaptionRuns(i, first, j));
                    }
                    if let Some(scope) = nested {
                        current = Some((scope, j, run.placement));
                    }
                }
                if nested.is_some() {
                    r.caption_runs.insert((i, j));
                }
            }
            if let Some((scope, first, pos)) = current {
                r.push(scope, pos, Entry::CaptionRuns(i, first, mp.runs.len()));
            }
        }
        for i in 0..m.paragraphs.len() {
            if !grouped.contains(&i) {
                let (scope, pos) = r.paragraph_position(i);
                r.push(scope, pos, Entry::Para(i));
            }
        }
        for entries in r.entries.values_mut() {
            entries.sort_by_key(|x| x.0);
        }
        Ok(r)
    }
    fn push(&mut self, scope: Scope, pos: SafeInteger, v: Entry) {
        self.entries.entry(scope).or_default().push((pos, v));
    }
    fn rule(&self, i: usize) -> Option<&'a MappingRule> {
        self.m.paragraphs[i]
            .rule
            .map(|r| &self.m.profile.rules[idx(r)])
    }
    fn lookup(&self, ed: SafeInteger) -> Result<usize> {
        self.mapped_by_ed
            .get(&ed)
            .copied()
            .ok_or_else(|| invalid("Missing retained paragraph for projection relationship"))
    }
    fn scope(&self, pos: SafeInteger, caption: Option<SafeInteger>) -> Scope {
        if let Some(c) = caption {
            for p in self.s.parents(pos) {
                let n = self.s.node(p);
                if matches!(
                    self.s.native.name(n),
                    "Table" | "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "MultiStateObject"
                ) {
                    return Scope::Caption(p, c);
                }
            }
        }
        for p in self.s.parents(pos) {
            if matches!(
                self.s.native.name(self.s.node(p)),
                "Footnote" | "EndnoteRange" | "Cell"
            ) {
                return Scope::Body(p);
            }
        }
        Scope::Root
    }
    fn native_container(&self, i: usize) -> Option<SafeInteger> {
        let p = &self.e.paragraphs[idx(self.m.paragraphs[i].paragraph)];
        self.s.parents(p.placement).find(|&p| {
            matches!(
                self.s.native.name(self.s.node(p)),
                "Story" | "XmlStory" | "Footnote" | "EndnoteRange" | "Cell"
            )
        })
    }
    fn paragraph_position(&self, i: usize) -> (Scope, SafeInteger) {
        let p = &self.m.paragraphs[i];
        let ep = &self.e.paragraphs[idx(p.paragraph)];
        let pos = p
            .runs
            .first()
            .map(|r| ep.runs[idx(r.run)].placement)
            .into_iter()
            .chain(
                p.math_fields
                    .iter()
                    .map(|&i| self.e.resolved.math_tools_fields[idx(i)].insertion_boundary),
            )
            .min()
            .unwrap_or(ep.placement);
        // A leading call/table run belongs to its outer paragraph, before its nested content.
        (self.scope(ep.placement, ep.caption_node), pos)
    }
    fn error(&self, i: usize, message: &str) -> EngineError {
        at(
            "invalid_pandoc_relation",
            message,
            &self.e.paragraphs[idx(self.m.paragraphs[i].paragraph)].source,
        )
    }
    fn block_tags(&self, entry: Entry) -> Vec<(Option<SafeInteger>, SafeInteger)> {
        if !self.e.profile.keep_source_tagging {
            return vec![];
        }
        let paragraph = |i: usize| self.e.paragraphs[idx(self.m.paragraphs[i].paragraph)].placement;
        let pos = match entry {
            Entry::Para(i) | Entry::Definition(i) | Entry::CaptionRuns(i, _, _) => paragraph(i),
            Entry::Table(_, p) | Entry::Figure(p) => p,
            Entry::Math(i) => self.prep.public.math_requests[i].occurrence.owner,
            Entry::List(i) => match self.prep.lists.lists[i].items[0][0] {
                ListBlock::Paragraph(p) => paragraph(idx(p)),
                _ => return vec![],
            },
        };
        let story = self
            .s
            .parents(pos)
            .find(|&p| matches!(self.s.native.name(self.s.node(p)), "Story" | "XmlStory"));
        let mut ancestors = self.s.physical_parents(self.s.node(pos));
        if !ancestors.any(|n| self.s.native.name(n) == "ParagraphStyleRange") {
            return vec![];
        }
        let mut tags = ancestors
            .take_while(|&n| {
                !matches!(
                    self.s.native.name(n),
                    "Story" | "XmlStory" | "Cell" | "Footnote" | "EndnoteRange"
                )
            })
            .filter(|n| self.s.tags.contains_key(n))
            .map(|n| (story, n))
            .collect::<Vec<_>>();
        tags.reverse();
        tags
    }
    fn close_tags(
        &mut self,
        groups: &mut Vec<((Option<SafeInteger>, SafeInteger), Vec<Value>)>,
        keep: usize,
        blocks: &mut Vec<Value>,
    ) -> Result<()> {
        while groups.len() > keep {
            let ((_, n), mut parent) = groups.pop().unwrap();
            let attrs = self.tag_attrs(n)?;
            parent.push(tag("Div", tuple!(attrs, arr(std::mem::take(blocks)))));
            *blocks = parent;
        }
        Ok(())
    }
    fn blocks(&mut self, scope: Scope) -> Result<Vec<Value>> {
        if self.active.len() >= 128 || !self.active.insert(scope) {
            return Err(invalid(
                "Cyclic or excessively nested projection relationship",
            ));
        }
        self.visited.insert(scope);
        let len = self.entries.get(&scope).map_or(0, Vec::len);
        let mut out = vec![];
        let mut groups = vec![];
        for j in 0..len {
            let entry = self.entries[&scope][j].1;
            let tags = self.block_tags(entry);
            let keep = groups
                .iter()
                .map(|(id, _)| id)
                .zip(&tags)
                .take_while(|(a, b)| a == b)
                .count();
            self.close_tags(&mut groups, keep, &mut out)?;
            for &tag in &tags[keep..] {
                spend(&mut self.left, 128)?;
                groups.push((tag, std::mem::take(&mut out)));
            }
            spend(&mut self.left, 128)?;
            match entry {
                Entry::Para(i) => out.extend(self.para(i, false)?),
                Entry::CaptionRuns(i, from, to) => out.extend(self.caption_fragment(i, from, to)?),
                Entry::List(i) => out.push(pandoc::list(&self.prep.lists, i, &mut |p| {
                    self.para(idx(p), false)
                })?),
                Entry::Table(i, pos) => out.push(self.table(i, pos)?),
                Entry::Figure(pos) => out.push(self.figure(pos, &[])?),
                Entry::Math(i) => {
                    let inline = self.field_inlines(i)?;
                    let pos = self.prep.public.math_requests[i].occurrence.owner;
                    let inline = self.link(pos, inline)?;
                    out.push(tag("Para", arr(inline)));
                }
                Entry::Definition(term) => {
                    let mut term_value = self.only_inlines(term)?;
                    if let Some(rule) = self.rule(term) {
                        if !rule.roles.is_empty() {
                            term_value = vec![tag(
                                "Span",
                                tuple!(self.attrs(&rule.roles, None), arr(term_value)),
                            )];
                        }
                    }
                    let mut defs = vec![];
                    for j in 0..self.definitions[&term].len() {
                        let i = self.definitions[&term][j];
                        let is_definition = self.rule(i).is_some_and(|r| {
                            matches!(r.target, MappingTarget::DefinitionList { .. })
                        });
                        defs.push(arr(self.para(i, is_definition)?));
                    }
                    out.push(tag(
                        "DefinitionList",
                        tuple!(tuple!(arr(term_value), arr(defs))),
                    ));
                }
            }
        }
        self.close_tags(&mut groups, 0, &mut out)?;
        self.active.remove(&scope);
        Ok(out)
    }
    fn only_inlines(&mut self, i: usize) -> Result<Vec<Value>> {
        let mut blocks = self.para(i, true)?;
        if blocks.len() == 1 && matches!(blocks[0]["t"].as_str(), Some("Plain" | "Para")) {
            if let Value::Array(v) = blocks[0]["c"].take() {
                return Ok(v);
            }
        }
        Err(self.error(i, "Expected one paragraph of inline content"))
    }
    pub fn leftover(&self) -> u64 {
        self.left
    }
    pub fn document(&mut self) -> Result<Value> {
        let mut meta = serde_json::Map::new();
        for (k, v) in &self.prep.public.target.metadata {
            if k.trim().is_empty() {
                return Err(invalid("Empty metadata key"));
            }
            meta.insert(k.clone(), self.metadata(v, 0)?);
        }
        self.visited.clear();
        let blocks = self.blocks(Scope::Root)?;
        if let Some((scope, _)) = self
            .entries
            .iter()
            .find(|(scope, _)| !self.visited.contains(scope))
        {
            let p = match *scope {
                Scope::Body(p) | Scope::Caption(p, _) => p,
                Scope::Root => unreachable!(),
            };
            let src = self.s.native.source(self.s.node(p), &mut self.left)?;
            return Err(at(
                "unprojected_pandoc_content",
                "Retained content has no reachable native container or call",
                &src,
            ));
        }
        if !self.internal_targets.is_empty() {
            let mut anchors = BTreeMap::new();
            let mut pending = blocks.iter().collect::<Vec<_>>();
            while let Some(v) = pending.pop() {
                let attrs = match v["t"].as_str() {
                    Some("Header") => v["c"].get(1),
                    Some(
                        "Div" | "Span" | "Code" | "CodeBlock" | "Link" | "Image" | "Figure"
                        | "Table",
                    ) => v["c"].get(0),
                    _ => None,
                };
                if let Some(id) = attrs
                    .and_then(|a| a.get(0))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    *anchors.entry(id).or_insert(0usize) += 1;
                }
                match v {
                    Value::Array(a) => {
                        spend(&mut self.left, a.len() * 8)?;
                        pending.extend(a)
                    }
                    Value::Object(o) => pending.extend(o.values()),
                    _ => {}
                }
            }
            for &n in &self.internal_targets {
                if anchors.get(self.target_id(n)?) != Some(&1) {
                    return Err(at(
                        "unresolved_pandoc_link",
                        "Internal link has no unique retained AST anchor",
                        &self.e.resolved.reference_graph.nodes[&n].source,
                    ));
                }
            }
        }
        let mut ast = serde_json::Map::new();
        ast.insert("pandoc-api-version".into(), json!([1, 23, 1, 1]));
        ast.insert("meta".into(), Value::Object(meta));
        ast.insert("blocks".into(), arr(blocks));
        Ok(Value::Object(ast))
    }
    fn metadata(&mut self, v: &ProjectionMetadata, depth: usize) -> Result<Value> {
        if depth > 64 {
            return Err(invalid("Excessive typed metadata nesting"));
        }
        spend(&mut self.left, 128)?;
        use ProjectionMetadata::*;
        Ok(match v {
            MetaBool(v) => tag("MetaBool", (*v).into()),
            MetaString(s) => {
                spend(&mut self.left, s.len())?;
                tag("MetaString", s.as_str().into())
            }
            MetaMap(map) => {
                let mut obj = serde_json::Map::new();
                for (k, v) in map {
                    obj.insert(k.clone(), self.metadata(v, depth + 1)?);
                }
                tag("MetaMap", Value::Object(obj))
            }
            MetaList(v) => tag(
                "MetaList",
                arr(v
                    .iter()
                    .map(|v| self.metadata(v, depth + 1))
                    .collect::<Result<_>>()?),
            ),
            MetaInlines(p) => {
                let i = self.meta_id(p)?;
                tag("MetaInlines", arr(self.only_inlines(i)?))
            }
            MetaBlocks(ps) => {
                let mut blocks = vec![];
                for p in ps {
                    let i = self.meta_id(p)?;
                    blocks.extend(self.para(i, false)?);
                }
                tag("MetaBlocks", arr(blocks))
            }
        })
    }
    fn meta_id(&self, p: &ProjectionParagraph) -> Result<usize> {
        if p.editorial != self.m.editorial {
            return Err(invalid("Foreign metadata paragraph"));
        }
        self.lookup(p.paragraph)
    }
    pub fn note(&self, p: &EditorialParagraph) -> Option<NoteKind> {
        self.s
            .parents(p.placement)
            .find_map(|pos| self.note_kinds.get(&self.s.node(pos)).copied())
    }
}
