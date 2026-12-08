use super::numbering::Counters;
use super::*;

type Slot = (usize, Option<usize>);
#[derive(Clone, Copy)]
enum Insertion {
    Equation(usize),
    Reference(usize),
}
struct Attached {
    boundary: SafeInteger,
    item: Insertion,
    links: Vec<usize>,
}
pub(super) struct Body<'a> {
    pub(super) bare_endnotes: Vec<(usize, usize, SafeInteger)>,
    pub(super) media_ids: BTreeMap<String, usize>,
    pub(super) endnote_paragraphs: Vec<(usize, SafeInteger)>,
    d: &'a HubDraft,
    t: &'a TaggedDocument,
    sorted: &'a ResolvedSource,
    s: &'a Source<'a>,
    c: &'a CompoundDocument,
    catalog: &'a Catalog<'a>,
    same_spacing: BTreeSet<usize>,
    frames: super::frames::Frames,
    children: Vec<Vec<usize>>,
    slots: BTreeMap<Slot, Vec<Attached>>,
    placements: BTreeMap<SafeInteger, Vec<usize>>,
    links: BTreeMap<usize, Vec<usize>>,
    image_counts: BTreeMap<String, usize>,
    emitted_references: BTreeSet<usize>,
    media: BTreeMap<usize, Vec<usize>>,
    table_files: BTreeMap<(SafeInteger, SafeInteger), usize>,
    equations: BTreeMap<usize, usize>,
    tables: BTreeMap<usize, usize>,
    omitted: BTreeSet<SafeInteger>,
    terms: BTreeMap<SafeInteger, Vec<usize>>,
    counters: Counters,
    chapter: Option<&'a str>,
}
impl<'a> Body<'a> {
    pub(super) fn new(
        d: &'a HubDraft,
        t: &'a TaggedDocument,
        sorted: &'a ResolvedSource,
        s: &'a Source<'a>,
        c: &'a CompoundDocument,
        catalog: &'a Catalog<'a>,
        b: &mut Budget,
    ) -> Result<Self> {
        b.charge(t.nodes.len().saturating_mul(64))?;
        let mut children = vec![vec![]; t.nodes.len()];
        for (i, n) in t.nodes.iter().enumerate() {
            if let Some(p) = n.parent {
                children[p.get() as usize].push(i);
            }
        }
        let mut same_spacing = BTreeSet::new();
        for siblings in &children {
            let mut elements = siblings
                .iter()
                .copied()
                .filter(|&i| t.nodes[i].name.is_some());
            let (mut first, mut second) = (elements.next(), elements.next());
            for third in elements {
                let a = &t.nodes[first.unwrap()];
                let c = &t.nodes[third];
                let pstyle = "{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle";
                if [a, c].iter().all(|n| generated(n, "genPara"))
                    && a.attributes
                        .get(pstyle)
                        .is_some_and(|style| Some(style) == c.attributes.get(pstyle))
                {
                    b.charge(48)?;
                    same_spacing.insert(first.unwrap());
                }
                first = second;
                second = Some(third);
            }
        }
        let frames = super::frames::Frames::new(t, sorted, &children, b)?;
        let mut source_links = BTreeMap::<SafeInteger, Vec<usize>>::new();
        if !t.math_tools_fields.is_empty()
            || d.references.elements.iter().any(|r| r.attachment.is_some())
        {
            for (i, r) in d.references.elements.iter().enumerate() {
                if r.name == "link"
                    && r.use_source == r.source_node
                    && !matches!(r.remap, Some("EndnoteRange" | "EndnoteMarker"))
                {
                    b.charge(64)?;
                    source_links.entry(r.placement).or_default().push(i);
                }
            }
        }
        let mut slots = BTreeMap::<Slot, Vec<Attached>>::new();
        let mut attach =
            |a: TaggedAttachment, placement, boundary, item, b: &mut Budget| -> Result<()> {
                b.charge(std::mem::size_of::<Attached>())?;
                let mut links = Vec::new();
                if !source_links.is_empty() {
                    let mut at = Some(placement);
                    while let Some(p) = at {
                        b.charge(1)?;
                        if let Some(group) = source_links.get(&p) {
                            b.charge(group.len().saturating_mul(8))?;
                            links.extend(group.iter().rev().copied());
                        }
                        at = sorted.ordered_nodes[p.get() as usize].parent;
                    }
                    links.reverse();
                }
                let key = (a.parent.get() as usize, a.before.map(|v| v.get() as usize));
                slots.entry(key).or_default().push(Attached {
                    boundary,
                    item,
                    links,
                });
                Ok(())
            };
        let mut equations = BTreeMap::new();
        for (i, e) in d.equations.iter().enumerate() {
            b.charge(96)?;
            if let Some(field) = &e.field {
                let occurrence = &sorted.math_tools_fields[field.resolved_field.get() as usize];
                attach(
                    field.attachment,
                    occurrence.field_placement,
                    occurrence.insertion_boundary,
                    Insertion::Equation(i),
                    b,
                )?;
            }
            if let Some(m) = e.media_placement {
                equations.insert(m.get() as usize, i);
            }
        }
        let mut placements = BTreeMap::<_, Vec<_>>::new();
        let mut run_links = BTreeMap::<_, Vec<_>>::new();
        for (i, r) in d.references.elements.iter().enumerate() {
            b.charge(96 + r.content_runs.len().saturating_mul(64))?;
            if let Some(a) = r.attachment {
                attach(a, r.placement, r.placement, Insertion::Reference(i), b)?;
            } else if r.content_runs.is_empty() {
                placements.entry(r.placement).or_default().push(i);
            }
            for run in &r.content_runs {
                run_links
                    .entry((run.paragraph, run.run))
                    .or_default()
                    .push(i);
            }
        }
        // The projections supply fields and references separately. If both arrive in
        // one tagged slot, interleave them at their original ordered occurrence boundaries.
        for items in slots.values_mut() {
            if items
                .iter()
                .any(|a| matches!(a.item, Insertion::Reference(_)))
                && !items.is_sorted_by_key(|a| a.boundary)
            {
                b.charge(items.len().saturating_mul(
                    std::mem::size_of::<Attached>() + items.len().ilog2() as usize,
                ))?;
                items.sort_by_key(|a| a.boundary);
            }
        }
        // Keep outer-to-inner occurrence order. A uniform inline span can share its
        // ancestor link with neighboring siblings without duplicating their text.
        let mut links = BTreeMap::<usize, Vec<usize>>::new();
        for (i, n) in t.nodes.iter().enumerate().rev() {
            if let Some(r) = n.run
                && let Some(rs) = run_links.get(&(r.paragraph, r.run))
            {
                b.charge(64 + rs.len() * 8)?;
                links.insert(i, rs.clone());
            } else if generated(n, "genSpan")
                && let Some(first) = children[i].first().and_then(|j| links.get(j))
            {
                let mut length = first.len();
                for j in &children[i][1..] {
                    let other = links.get(j).map_or(&[][..], Vec::as_slice);
                    b.charge(length.min(other.len()))?;
                    length = first[..length]
                        .iter()
                        .zip(other)
                        .take_while(|(a, b)| a == b)
                        .count();
                }
                // An attachment can share this tagged slot while belonging to a different
                // physical link. Only lift a wrapper shared by the inserted content too.
                for (_, items) in slots.range((i, None)..=(i, Some(usize::MAX))) {
                    for attached in items {
                        b.charge(1 + length.min(attached.links.len()))?;
                        length = first[..length]
                            .iter()
                            .zip(&attached.links)
                            .take_while(|(a, b)| a == b)
                            .count();
                    }
                }
                // A style range can enclose a hyperlink or itself lie inside one.
                // Only lift the prefix whose actual source contains this physical placement.
                let mut ancestors = BTreeSet::new();
                let mut parent = n.placement;
                while let Some(j) = parent {
                    b.charge(32)?;
                    ancestors.insert(j);
                    parent = sorted.ordered_nodes[j.get() as usize].parent;
                }
                length = first[..length]
                    .iter()
                    .take_while(|&&r| ancestors.contains(&d.references.elements[r].placement))
                    .count();
                if length > 0 {
                    b.charge(64 + length * 8)?;
                    links.insert(i, first[..length].to_vec());
                }
            }
        }
        b.charge(
            (d.media.placements.len()
                + d.tables.len()
                + d.references.index_terms.len()
                + d.math_omissions.len())
            .saturating_mul(96),
        )?;
        let mut terms = BTreeMap::<_, Vec<_>>::new();
        for (i, t) in d.references.index_terms.iter().enumerate() {
            if let Some(p) = t.placement {
                terms.entry(p).or_default().push(i);
            }
        }
        let mut omitted: BTreeSet<_> = d.math_omissions.iter().copied().collect();
        for table in &d.tables {
            b.charge(table.suppressed_spans.len().saturating_mul(64))?;
            omitted.extend(&table.suppressed_spans);
        }
        let mut media = BTreeMap::<_, Vec<_>>::new();
        for (i, m) in d.media.placements.iter().enumerate() {
            media
                .entry(m.tagged_node.get() as usize)
                .or_default()
                .push(i);
        }
        b.charge(d.media.table_alternatives.len().saturating_mul(64))?;
        let table_files = d
            .media
            .table_alternatives
            .iter()
            .filter_map(|f| {
                Some((
                    (f.tagged_table, f.alternative),
                    f.resource.asset?.get() as usize,
                ))
            })
            .collect();
        Ok(Self {
            bare_endnotes: vec![],
            media_ids: BTreeMap::new(),
            endnote_paragraphs: vec![],
            d,
            t,
            sorted,
            s,
            c,
            catalog,
            same_spacing,
            frames,
            image_counts: BTreeMap::new(),
            emitted_references: BTreeSet::new(),
            children,
            slots,
            placements,
            links,
            terms,
            omitted,
            equations,
            media,
            table_files,
            tables: d
                .tables
                .iter()
                .enumerate()
                .map(|(i, t)| (t.tagged_node.get() as usize, i))
                .collect(),
            counters: Default::default(),
            chapter: (0..s.xml.len())
                .find(|&i| s.name(i) == "ChapterNumberPreference")
                .and_then(|i| s.attr(i, "ChapterNumber")),
        })
    }
    fn transition(
        &self,
        active: &mut Vec<usize>,
        next: &[usize],
        w: &mut Writer,
        b: &mut Budget,
    ) -> Result<()> {
        b.charge(active.len().min(next.len()))?;
        let common = active.iter().zip(next).take_while(|(a, b)| a == b).count();
        for _ in common..active.len() {
            w.close("link")?;
        }
        active.truncate(common);
        for &r in &next[common..] {
            b.charge(8)?;
            self.reference_start(&self.d.references.elements[r], w)?;
            active.push(r);
        }
        Ok(())
    }
    fn inserts(
        &mut self,
        parent: usize,
        before: Option<usize>,
        active: &mut Vec<usize>,
        w: &mut Writer,
        b: &mut Budget,
    ) -> Result<()> {
        let inherited = self.links.get(&parent).map_or(0, Vec::len);
        if let Some(list) = self.slots.get(&(parent, before)) {
            for attached in list {
                if let Insertion::Reference(i) = attached.item
                    && (self.d.references.elements[i].name != "anchor"
                        || !self.emitted_references.insert(i))
                {
                    continue;
                }
                let next = attached
                    .links
                    .get(inherited..)
                    .ok_or_else(|| invalid("Invalid Hub attachment link ancestry"))?;
                self.transition(active, next, w, b)?;
                match attached.item {
                    Insertion::Equation(i) => {
                        w.raw("<d:inlineequation xmlns=\"\" role=\"mathtools\">")?;
                        w.raw(&self.d.equations[i].result.mathml)?;
                        w.raw("</d:inlineequation>")?;
                    }
                    Insertion::Reference(i) => {
                        let r = &self.d.references.elements[i];
                        self.reference_start(r, w)?;
                        w.close(r.name)?;
                    }
                }
            }
        }
        Ok(())
    }
    fn reference_start(&self, r: &HubReference, w: &mut Writer) -> Result<()> {
        w.open(r.name)?;
        for (k, v) in [
            ("xml:id", r.id.as_deref()),
            ("linkend", r.linkend.as_deref()),
            ("xlink:href", r.href.as_deref()),
            ("role", r.role),
            ("remap", r.remap),
        ] {
            if let Some(v) = v {
                w.attr(k, v)?;
            }
        }
        w.raw(">")
    }
    fn style(&self, i: usize, kind: &str) -> Option<&str> {
        self.t.nodes[i]
            .attributes
            .get(if kind == "para" {
                "{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle"
            } else {
                "{http://ns.adobe.com/AdobeInDesign/4.0/}cstyle"
            })
            .map(String::as_str)
    }
    pub(super) fn render(
        &mut self,
        w: &mut Writer,
        diags: &mut Vec<Diagnostic>,
        b: &mut Budget,
    ) -> Result<()> {
        let mut group: Option<Vec<(&str, &str)>> = None;
        for j in 0..self.children[0].len() {
            let i = self.children[0][j];
            let local = self.t.nodes[i].name.as_ref().map(|q| q.local.as_str());
            if local == Some("parsep") {
                continue;
            }
            let r = self
                .style(i, "para")
                .and_then(|v| self.catalog.rule("para", v));
            let bg = r.and_then(|r| background(r).map(|pair| (r, pair)));
            let sig = bg.map(|(r, _)| {
                r.properties
                    .attributes
                    .iter()
                    .filter(|(k, _)| k.starts_with("hub:para-"))
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect::<Vec<_>>()
            });
            if sig != group {
                if group.is_some() {
                    w.close("sidebar")?;
                }
                if let Some((r, (suffix, remap))) = bg {
                    w.open("sidebar")?;
                    w.attr("role", &format!("{}_{suffix}", r.name))?;
                    w.attr("remap", remap)?;
                    w.raw(">")?;
                }
                group = sig;
            }
            let mut active = Vec::new();
            self.inserts(0, Some(i), &mut active, w, b)?;
            self.transition(&mut active, &[], w, b)?;
            self.child(0, i, 0, false, w, diags, b)?;
        }
        let mut active = Vec::new();
        self.inserts(0, None, &mut active, w, b)?;
        self.transition(&mut active, &[], w, b)?;
        if group.is_some() {
            w.close("sidebar")?;
        }
        Ok(())
    }
    fn content(
        &mut self,
        i: usize,
        depth: usize,
        in_para: bool,
        w: &mut Writer,
        diags: &mut Vec<Diagnostic>,
        b: &mut Budget,
    ) -> Result<()> {
        let inherited = self.links.get(&i).map_or(0, Vec::len);
        let mut active = Vec::<usize>::new();
        for j in 0..self.children[i].len() {
            let child = self.children[i][j];
            self.inserts(i, Some(child), &mut active, w, b)?;
            // The tagged destination emits its anchor through the retained insertion slot.
            // Its empty carrier cannot open or close a text link.
            let n = &self.t.nodes[child];
            let empty_destination = n
                .placement
                .is_some_and(|p| !self.placements.contains_key(&p))
                && (generated(n, "genAnchor")
                    || n.origin == TagOrigin::Native
                        && n.name.as_ref().is_some_and(|q| {
                            q.namespace.is_none()
                                && matches!(
                                    q.local.as_str(),
                                    "HyperlinkTextDestination" | "ParagraphDestination"
                                )
                        }));
            if !empty_destination {
                let next = self.links.get(&child).map_or(&[][..], Vec::as_slice);
                let next = next
                    .get(inherited..)
                    .ok_or_else(|| invalid("Invalid Hub child link ancestry"))?;
                self.transition(&mut active, next, w, b)?;
            }
            self.child(i, child, depth + 1, in_para, w, diags, b)?;
        }
        self.inserts(i, None, &mut active, w, b)?;
        self.transition(&mut active, &[], w, b)
    }
    fn child(
        &mut self,
        parent: usize,
        child: usize,
        depth: usize,
        in_para: bool,
        w: &mut Writer,
        diags: &mut Vec<Diagnostic>,
        b: &mut Budget,
    ) -> Result<()> {
        let slots = self.slots.get(&(parent, Some(child)));
        let mut wrapped = false;
        for j in 0..slots.map_or(0, Vec::len) {
            let Insertion::Reference(index) = self.slots[&(parent, Some(child))][j].item else {
                continue;
            };
            let r = &self.d.references.elements[index];
            if r.name != "link" {
                continue;
            }
            if !in_para {
                w.raw("<para>")?;
            }
            self.reference_start(r, w)?;
            self.node(child, depth, true, w, diags, b)?;
            w.close("link")?;
            if !in_para {
                w.close("para")?;
            }
            wrapped = true;
        }
        if !wrapped {
            self.node(child, depth, in_para, w, diags, b)?;
        }
        Ok(())
    }
    fn diagnostic(
        &self,
        i: usize,
        code: &str,
        message: &str,
        diags: &mut Vec<Diagnostic>,
        b: &mut Budget,
    ) -> Result<()> {
        let source = self.t.nodes[i].source_node.map(|i| i.get() as usize);
        let part = source.map(|i| self.c.parts[self.c.nodes[i].part.get() as usize].as_str());
        b.charge(192 + message.len() + part.map_or(0, str::len))?;
        diags.push(Diagnostic {
            phase: "hub".into(),
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            part: part.map(str::to_owned),
            locator: source.map(|i| self.s.xml[i].locator),
        });
        Ok(())
    }
    fn node(
        &mut self,
        i: usize,
        depth: usize,
        in_para: bool,
        w: &mut Writer,
        diags: &mut Vec<Diagnostic>,
        b: &mut Budget,
    ) -> Result<()> {
        if self.frames.extracted.contains(&i) {
            w.open("anchor")?;
            w.attr("xml:id", &format!("id_frame_{i}"))?;
            return w.raw("/>");
        }
        if let Some(frames) = self.frames.before.remove(&i) {
            for frame in frames {
                self.node_inner(frame, depth, false, w, diags, b)?;
            }
        }
        let start = w.position();
        self.node_inner(i, depth, in_para, w, diags, b)?;
        if !self.t.nodes[i]
            .name
            .as_ref()
            .is_some_and(|q| q.local == "genPara")
            && start < w.position()
            && let Some(owner) = self.t.nodes[i].endnote_owner
        {
            if let Some((_, end, last)) = self.bare_endnotes.last_mut()
                && *last == owner
                && *end == start
            {
                *end = w.position();
            } else {
                b.charge(32)?;
                self.bare_endnotes.push((start, w.position(), owner));
            }
        }
        if let Some(frames) = self.frames.after.remove(&i) {
            for frame in frames {
                self.node_inner(frame, depth, false, w, diags, b)?;
            }
        }
        Ok(())
    }
    fn node_inner(
        &mut self,
        i: usize,
        depth: usize,
        in_para: bool,
        w: &mut Writer,
        diags: &mut Vec<Diagnostic>,
        b: &mut Budget,
    ) -> Result<()> {
        if depth > 96 {
            return Err(EngineError::limit("Derived Hub nesting"));
        }
        if self.omitted.contains(&safe(i)) {
            return Ok(());
        }
        let n = &self.t.nodes[i];
        if let Some(q) = &n.name
            && match n.origin {
                TagOrigin::Embedded => true,
                TagOrigin::Generated | TagOrigin::Run => q.namespace.as_deref() != Some(IDML),
                TagOrigin::Native => q.namespace.is_some(),
            }
        {
            let extra = self.d.effective_options.values["hub-other-elementnames-whitelist"]
                .as_str()
                .unwrap_or("");
            let name = qualified(q);
            let allowed = extra.split(',').any(|v| v == name);
            let math = q.namespace.as_deref() == Some("http://www.w3.org/1998/Math/MathML");
            if allowed || math {
                let mut a = Attrs::new();
                let mut ns = Attrs::new();
                let mut anc = Some(i);
                while let Some(j) = anc {
                    for (k, v) in &self.t.nodes[j].namespaces {
                        b.charge(96 + k.len() + v.len())?;
                        ns.entry(declaration(k)).or_insert_with(|| v.clone());
                    }
                    anc = self.t.nodes[j].parent.map(|p| p.get() as usize);
                }
                for (k, v) in &n.namespaces {
                    ns.insert(declaration(k), v.clone());
                }
                if let Some(uri) = &q.namespace {
                    ns.insert(declaration(q.prefix.as_deref().unwrap_or("")), uri.into());
                } else {
                    ns.insert("xmlns".into(), "".into());
                }
                for (k, v) in &n.attributes {
                    let name = if let Some((uri, local)) =
                        k.strip_prefix('{').and_then(|s| s.split_once('}'))
                    {
                        if matches!(uri, IDML | AID | AID5) {
                            continue;
                        }
                        if uri == XML {
                            format!("xml:{local}")
                        } else {
                            let prefix = ns
                                .iter()
                                .find_map(|(k, v)| {
                                    (v == uri).then(|| k.strip_prefix("xmlns:")).flatten()
                                })
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    let mut j = 0;
                                    while ns.contains_key(&format!("xmlns:ns{j}")) {
                                        j += 1;
                                    }
                                    let p = format!("ns{j}");
                                    ns.insert(declaration(&p), uri.into());
                                    p
                                });
                            format!("{prefix}:{local}")
                        }
                    } else {
                        k.clone()
                    };
                    a.insert(name, v.clone());
                }
                a.extend(ns);
                if let Some(style) = self.style(i, "para") {
                    a.insert("role".into(), self.catalog.role("para", style));
                }
                if let Some(v) = &n.source_path {
                    a.insert("srcpath".into(), v.clone());
                }
                w.start(&name, &a)?;
                self.content(i, depth, in_para, w, diags, b)?;
                return w.close(&name);
            }
            if q.prefix.is_some()
                || !matches!(q.namespace.as_deref(), None | Some(DB))
                || !docbook_name(&q.local)
            {
                self.diagnostic(
                    i,
                    "hub_whitelist_omission",
                    &format!("Element {name} and its content omitted by Hub whitelist"),
                    diags,
                    b,
                )?;
                return Ok(());
            }
        }
        if generated(n, "genFrame") && self.children[i].is_empty() {
            return Ok(());
        }
        if let Some(placements) = self.media.get(&i) {
            let count = placements.len();
            for j in 0..count {
                self.image(self.media[&i][j], in_para, w, b)?;
            }
            return Ok(());
        }
        if let Some(&t) = self.tables.get(&i) {
            return self.table(t, depth, w, diags, b);
        }
        let name = n.name.as_ref().map(|q| q.local.as_str());
        if let Some(p) = n.placement {
            if let Some(terms) = self.terms.get(&p)
                && name == Some("PageReference")
            {
                for &term in terms {
                    super::super::index_terms::write(
                        self.s,
                        &self.d.references.index_terms[term],
                        &Attrs::new(),
                        w,
                    )?;
                }
                return Ok(());
            }
            if let Some(refs) = self.placements.get(&p) {
                for &r in refs {
                    if !self.emitted_references.insert(r) {
                        continue;
                    }
                    let r = &self.d.references.elements[r];
                    if r.name == "anchor" || r.number.is_some() {
                        let marker = r.remap == Some("EndnoteMarker");
                        if marker {
                            w.raw("<phrase role=\"hub:identifier\">")?;
                        }
                        self.reference_start(r, w)?;
                        if let Some(v) = r.number {
                            w.text(&v.to_string())?;
                        }
                        w.close(r.name)?;
                        if marker {
                            w.close("phrase")?;
                            if name == Some("tab") {
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }
        let Some(local) = name else {
            if let Some(r) = n.run {
                let run =
                    &self.sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize];
                if run.kind == RunKind::ProcessingInstruction {
                    w.leaf(self.s.xml[run.source_node.get() as usize])?;
                } else {
                    for s in run.text.split('\u{feff}') {
                        w.text(s)?;
                    }
                }
            } else if let Some(s) = n.source_node {
                let x = self.s.xml[s.get() as usize];
                if x.element_name().is_none() {
                    w.tagged_leaf(x, n.note_text_range, b)?;
                }
            }
            return Ok(());
        };
        let mut tag = match local {
            "genDoc" if generated(n, local) => return self.content(i, depth, in_para, w, diags, b),
            "ParagraphStyleRange" | "EndnoteRange" | "Endnote" => {
                return self.content(i, depth, in_para, w, diags, b);
            }
            "parsep"
            | "Properties"
            | "Column"
            | "PageReference"
            | "ParagraphDestination"
            | "HyperlinkTextDestination"
            | "genAnchor" => return Ok(()),
            "genPara" if generated(n, local) => {
                if in_para {
                    "phrase"
                } else {
                    "para"
                }
            }
            "genSpan" if generated(n, local) => "phrase",
            "genFrame" if generated(n, local) => "sidebar",
            "HiddenText" => "phrase",
            "Footnote" => "footnote",
            "Note" => "note",
            name if docbook_name(name) => name,
            _ => return Ok(()),
        };
        let props = &self.d.nodes[i].properties;
        if local == "HiddenText"
            && (props
                .attributes
                .get("condition")
                .is_some_and(|v| matches!(v.as_str(), "StoryID" | "PageStart" | "PageEnd")))
        {
            return Ok(());
        }
        let layout = if local == "genPara" { "para" } else { "inline" };
        let raw = self.style(i, layout).unwrap_or("");
        let rule = self.catalog.rule(layout, raw);
        let mut a = Attrs::new();
        for (k, v) in &props.attributes {
            if keep(k, v, layout)
                && effective_css(k, v, &props.attributes, layout, false)
                && !((k.starts_with("css:") || k == "xml:lang")
                    && rule.is_some_and(|r| r.properties.attributes.get(k) == Some(v)))
            {
                b.charge(96 + k.len() + v.len())?;
                a.insert(k.clone(), clean_value(k, v).into());
            }
        }
        if self.same_spacing.contains(&i)
            && let Some(v) =
                rule.and_then(|r| r.properties.attributes.get("hub:same-para-style-spacing"))
            && !props.attributes.contains_key("css:margin-bottom")
        {
            b.charge(96 + v.len())?;
            a.insert("css:margin-bottom".into(), v.clone());
        }
        if self.catalog.multiple_layers
            && let Some(layer) = n.attributes.get("{http://transpect.io/idml2xml}layer")
        {
            b.charge(96 + layer.len())?;
            a.insert("idml2xml:layer".into(), layer.clone());
        }
        if !raw.is_empty() && !(layout == "inline" && raw == "No character style") {
            a.insert("role".into(), self.catalog.role(layout, raw));
        }
        if local == "genFrame"
            && let Some(s) = n.source_node
        {
            a.insert("remap".into(), self.s.name(s.get() as usize).into());
            if self.frames.extracted.contains(&i) {
                a.insert("linkend".into(), format!("id_frame_{i}"));
            }
            if let Some(style) = self
                .s
                .attr(s.get() as usize, "AppliedObjectStyle")
                .and_then(|v| v.strip_prefix("ObjectStyle/"))
            {
                a.insert("role".into(), self.catalog.role("object", style));
            }
        }
        if local == "genPara" && in_para {
            a.insert(
                "role".into(),
                format!("idml2xml-para {}", a.get("role").map_or("", String::as_str)),
            );
        }
        if let Some(path) = &n.source_path {
            b.charge(path.len())?;
            a.insert("srcpath".into(), path.clone());
        }
        if self.d.references.note_only_superscripts.contains(&safe(i)) {
            tag = "phrase";
        }
        let all_tables = !self.children[i].is_empty()
            && self.children[i].iter().all(|j| self.tables.contains_key(j));
        let unwrap = tag == "phrase" && a.keys().all(|k| k == "srcpath")
            || matches!(tag, "phrase" | "superscript" | "subscript")
                && !a.contains_key("remap")
                && all_tables;
        if !unwrap {
            a.insert("xmlns".into(), DB.into());
            if tag == "para" && !self.sorted.reference_graph.notes.is_empty() {
                let mut placement = n.endnote_owner.or(n.placement);
                while let Some(at) = placement {
                    b.charge(1)?;
                    let placed = &self.sorted.ordered_nodes[at.get() as usize];
                    if self.s.name(placed.node.get() as usize) == "EndnoteRange" {
                        b.charge(32)?;
                        self.endnote_paragraphs.push((w.position(), at));
                        break;
                    }
                    placement = placed.parent;
                }
            }
            w.start(tag, &a)?;
        }
        if local == "tab"
            && n.run.is_some_and(|r| {
                self.sorted.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize].kind
                    == RunKind::Tab
            })
        {
            w.text("\t")?;
        }
        if local == "genPara" {
            self.counters.write(
                &props.attributes,
                rule.map(|r| &r.properties.attributes),
                self.chapter,
                w,
                b,
            )?;
        }
        for wrapper in props
            .wrappers
            .iter()
            .filter(|s| !all_tables || !matches!(s.as_str(), "superscript" | "subscript"))
        {
            match wrapper.as_str() {
                "numerator" | "denominator" => {
                    self.diagnostic(
                        i,
                        "R001",
                        "Preserved OpenType fraction text discarded by the reference",
                        diags,
                        b,
                    )?;
                    w.open("phrase")?;
                    w.attr("remap", wrapper)?;
                    w.raw(">")?;
                }
                "superscript" | "subscript" => {
                    w.open(wrapper)?;
                    w.raw(">")?;
                }
                _ => {
                    w.open("phrase")?;
                    w.attr("remap", wrapper)?;
                    w.raw(">")?;
                }
            }
        }
        self.content(
            i,
            depth,
            tag == "para" || in_para && !matches!(tag, "footnote" | "note" | "sidebar"),
            w,
            diags,
            b,
        )?;
        for wrapper in props
            .wrappers
            .iter()
            .rev()
            .filter(|s| !all_tables || !matches!(s.as_str(), "superscript" | "subscript"))
        {
            w.close(if matches!(wrapper.as_str(), "superscript" | "subscript") {
                wrapper
            } else {
                "phrase"
            })?;
        }
        if !unwrap {
            w.close(tag)?;
        }
        Ok(())
    }
    fn table(
        &mut self,
        index: usize,
        depth: usize,
        w: &mut Writer,
        diags: &mut Vec<Diagnostic>,
        b: &mut Budget,
    ) -> Result<()> {
        let t = &self.d.tables[index];
        w.start("informaltable", &t.attributes)?;
        if t.has_alternative {
            w.raw("<alt>")?;
            for (i, f) in t.alternative_files.iter().enumerate() {
                w.raw("<mediaobject><imageobject><imagedata")?;
                let name = self
                    .table_files
                    .get(&(t.tagged_node, safe(i)))
                    .map_or(f.fileref.as_str(), |&asset| {
                        self.d.media.assets[asset].name.as_str()
                    });
                w.attr("fileref", name)?;
                w.raw("/></imageobject></mediaobject>")?;
            }
            w.close("alt")?;
        }
        w.open("tgroup")?;
        if let Some(cols) = t.cols {
            w.attr("cols", &cols.get().to_string())?;
        }
        w.raw(">")?;
        for c in &t.columns {
            w.open("colspec")?;
            w.attr("colname", &c.colname)?;
            w.attr("colwidth", &c.colwidth)?;
            w.raw("/>")?;
        }
        for section in &t.sections {
            w.start(section.name, &Attrs::new())?;
            for r in &section.rows {
                w.start("row", &r.attributes)?;
                for e in &r.entries {
                    w.start("entry", &e.attributes)?;
                    for &i in &e.content {
                        self.node(i.get() as usize, depth + 1, false, w, diags, b)?;
                    }
                    w.close("entry")?;
                }
                w.close("row")?;
            }
            w.close(section.name)?;
        }
        w.raw("</tgroup></informaltable>")
    }
    fn image(&mut self, index: usize, in_para: bool, w: &mut Writer, b: &mut Budget) -> Result<()> {
        let m = &self.d.media.placements[index];
        let equation = self.equations.get(&index).map(|&i| &self.d.equations[i]);
        let tag = if in_para {
            "inlinemediaobject"
        } else {
            "mediaobject"
        };
        if !in_para {
            w.raw("<para>")?;
        }
        w.open(tag)?;
        if let Some([x, y]) = m.dimensions.shape_points {
            w.attr("css:width", &format!("{x}pt"))?;
            w.attr("css:height", &format!("{y}pt"))?;
        }
        w.raw(">")?;
        if let Some(alt) = m
            .alt
            .as_deref()
            .or(m.caption.as_deref())
            .or(equation.map(|_| m.fileref.as_str()))
        {
            w.raw("<alt>")?;
            if m.alt.is_none() && m.caption.is_none() && m.embedded {
                w.context(HubMetadata::EmbeddedAltDirectory)?;
            }
            w.text(alt)?;
            w.close("alt")?;
        }
        w.open("imageobject")?;
        if m.embedded {
            w.attr("role", "hub:embedded")?;
        } else if m.caption.is_some() && m.resource.placeholder.is_some() {
            w.attr("role", "missing-media")?;
        }
        w.raw(">")?;
        w.open("d:imagedata")?;
        w.attr("xmlns", "")?;
        w.raw(" xml:id=\"img_")?;
        w.context(HubMetadata::ImageBasename)?;
        w.raw("_")?;
        let raw = self
            .s
            .attr(m.source_node.get() as usize, "Self")
            .unwrap_or("");
        b.charge(128 + raw.len().saturating_mul(2))?;
        let stem: String = raw
            .chars()
            .filter(|&c| ::xml::common::is_name_char(c) && c != ':')
            .collect();
        let count = self.image_counts.entry(stem.clone()).or_default();
        let suffix = loop {
            *count += 1;
            b.charge(128 + stem.len().saturating_mul(2))?;
            let suffix = if *count == 1 {
                stem.clone()
            } else {
                format!("{stem}_{count}")
            };
            if let std::collections::btree_map::Entry::Vacant(entry) =
                self.media_ids.entry(format!("img__{suffix}"))
            {
                entry.insert(index);
                break suffix;
            }
        };
        w.raw(&suffix)?;
        w.raw("\"")?;
        if equation.is_none() {
            let file = m
                .resource
                .asset
                .and_then(|a| self.d.media.assets.get(a.get() as usize))
                .map_or(m.fileref.as_str(), |a| a.name.as_str());
            w.attr("fileref", file)?;
        }
        if let Some([x, y]) = m.dimensions.image_pixels {
            w.attr("css:width", &format!("{x}px"))?;
            w.attr("css:height", &format!("{y}px"))?;
        }
        w.raw(">")?;
        if let Some(eq) = equation {
            w.raw(&eq.result.mathml)?;
        }
        w.raw("</d:imagedata></imageobject>")?;
        for v in &m.variants {
            w.open("imageobject")?;
            w.attr("condition", &v.condition)?;
            w.raw("><imagedata")?;
            w.attr("fileref", &v.fileref)?;
            w.raw("/></imageobject>")?;
        }
        w.close(tag)?;
        if !in_para {
            w.close("para")?;
        }
        Ok(())
    }
}

fn docbook_name(local: &str) -> bool {
    matches!(
        local,
        "alt"
            | "anchor"
            | "book"
            | "hub"
            | "Body"
            | "para"
            | "info"
            | "informaltable"
            | "table"
            | "tgroup"
            | "colspec"
            | "tbody"
            | "row"
            | "entry"
            | "mediaobject"
            | "inlinemediaobject"
            | "tab"
            | "tabs"
            | "br"
            | "imageobject"
            | "imagedata"
            | "phrase"
            | "emphasis"
            | "sidebar"
            | "div"
            | "superscript"
            | "subscript"
            | "link"
            | "xref"
            | "footnote"
            | "note"
            | "keywordset"
            | "keyword"
            | "indexterm"
            | "primary"
            | "secondary"
            | "tertiary"
            | "quaternary"
            | "quinary"
            | "senary"
            | "septenary"
            | "octonary"
            | "nonary"
            | "denary"
            | "see"
            | "seealso"
            | "date"
            | "author"
            | "personname"
            | "tfoot"
            | "thead"
            | "linked-style"
            | "inlineequation"
            | "equation"
            | "styles"
            | "parastyles"
            | "inlinestyles"
            | "objectstyles"
            | "cellstyles"
            | "tablestyles"
            | "style"
    )
}
