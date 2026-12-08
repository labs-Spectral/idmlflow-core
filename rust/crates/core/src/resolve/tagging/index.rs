//! Placement, tag, namespace and native span indexes for one compatibility operation.
use super::*;

pub(super) struct View<'a> {
    pub(super) compound: &'a CompoundDocument,
    pub(super) package: &'a Package,
    pub(super) source: &'a ResolvedSource,
    pub(super) tags: BTreeMap<usize, &'a SourceXmlTag>,
    pub(super) ns: BTreeMap<&'a str, &'a str>,
    pub(super) backing: BTreeMap<usize, usize>,
    pub(super) cell_tags: BTreeSet<usize>,
    pub(super) layers: Vec<Option<&'a str>>,
    pub(super) multi_tags: BTreeSet<usize>,
    pub(super) tagged_stories: BTreeMap<usize, usize>,
    pub(super) paragraph_tags: BTreeSet<usize>,
    pub(super) sole_span: BTreeMap<usize, usize>,
    pub(super) unwrapped_shapes: BTreeSet<usize>,
    pub(super) cell_widths: BTreeMap<usize, &'a str>,
    pub(super) children: Vec<Vec<usize>>,
    pub(super) with_properties: BTreeSet<usize>,
    pub(super) span_signatures: BTreeMap<usize, [u8; 32]>,
    pub(super) actions: BTreeMap<usize, Vec<Action>>,
    pub(super) field_entries: BTreeMap<usize, Vec<FieldAction>>,
    pub(super) field_exits: BTreeMap<usize, Vec<FieldAction>>,
    pub(super) skip: BTreeSet<usize>,
    pub(super) references: BTreeMap<usize, Option<usize>>,
    pub(super) mixed_tagging: BTreeSet<usize>,
    pub(super) pseudoparas: BTreeSet<usize>,
    pub(super) styled_prose: BTreeSet<usize>,
    pub(super) nested: bool,
    pub(super) discard: bool,
    pub(super) fixed: bool,
}
pub(super) fn local(n: &XmlNode) -> &str {
    n.element_name()
        .filter(|q| q.namespace.is_none())
        .map_or("", |q| &q.local)
}
// Both selectors consult the physical source node's own attribute.
fn named_character_style(
    cache: &mut BTreeMap<usize, bool>,
    source: usize,
    xml: &XmlNode,
    b: &mut Budget,
) -> Result<bool> {
    use std::collections::btree_map::Entry;
    b.work(1)?;
    match cache.entry(source) {
        Entry::Occupied(entry) => Ok(*entry.get()),
        Entry::Vacant(entry) => {
            b.work(xml.attributes().len())?;
            b.indexes(1)?;
            let named = xml
                .attribute(None, "AppliedCharacterStyle")
                .is_some_and(|s| s.starts_with("CharacterStyle/"));
            entry.insert(named);
            Ok(named)
        }
    }
}
impl<'a> View<'a> {
    pub(super) fn xml(&self, src: usize) -> &'a XmlNode {
        self.compound.source(self.package, src).1
    }
    pub(super) fn src(&self, at: usize) -> usize {
        self.source.ordered_nodes[at].node.get() as usize
    }
    pub(super) fn name(&self, at: usize) -> &'a str {
        local(self.xml(self.src(at)))
    }
    pub(super) fn new(
        source: &'a ResolvedSource,
        compound: &'a CompoundDocument,
        package: &'a Package,
        discard: bool,
        fixed: bool,
        b: &mut Budget,
    ) -> Result<Self> {
        let n = source.ordered_nodes.len();
        b.indexes(n.saturating_mul(4))?;
        b.work(n.saturating_mul(8))?;
        let mut v = Self {
            compound,
            source,
            package,
            tags: BTreeMap::new(),
            ns: BTreeMap::new(),
            backing: BTreeMap::new(),
            cell_tags: BTreeSet::new(),
            layers: Vec::with_capacity(n),
            multi_tags: BTreeSet::new(),
            tagged_stories: BTreeMap::new(),
            paragraph_tags: BTreeSet::new(),
            sole_span: BTreeMap::new(),
            unwrapped_shapes: BTreeSet::new(),
            cell_widths: BTreeMap::new(),
            children: vec![vec![]; n],
            with_properties: BTreeSet::new(),
            span_signatures: BTreeMap::new(),
            actions: BTreeMap::new(),
            field_entries: BTreeMap::new(),
            field_exits: BTreeMap::new(),
            skip: BTreeSet::new(),
            references: BTreeMap::new(),
            mixed_tagging: BTreeSet::new(),
            pseudoparas: BTreeSet::new(),
            styled_prose: BTreeSet::new(),
            discard,
            fixed,
            nested: source.has_nested_instructions,
        };
        v.index_tags(b)?;
        v.index_placements(b)?;
        v.index_structures(b)?;
        v.index_paragraph_tags(b)?;
        v.index_actions(b)?;
        Ok(v)
    }
    fn index_tags(&mut self, b: &mut Budget) -> Result<()> {
        let mut uris = BTreeSet::new();
        for tag in self.source.xml_tags.iter().filter(|_| !self.discard) {
            let i = tag.source_node.get() as usize;
            b.indexes(1)?;
            self.tags.insert(i, tag);
            if tag.sole_cell_child
                && let Some(p) = self.compound.nodes[i].parent
            {
                b.indexes(1)?;
                self.cell_tags.insert(p.get() as usize);
            }
            for a in &tag.attributes {
                let attr = self.xml(a.get() as usize);
                if let (Some(prefix), Some(uri)) = (
                    attr.attribute(None, "Name")
                        .and_then(|s| s.strip_prefix("xmlns:")),
                    attr.attribute(None, "Value"),
                ) {
                    b.work(prefix.len() + uri.len())?;
                    b.indexes(2)?;
                    if uris.insert(uri)
                        && let Some(old) = self.ns.insert(prefix, uri)
                        && old != uri
                    {
                        return Err(EngineError::new(
                            "ambiguous_tag_namespace",
                            "tagging",
                            "Prefix has multiple namespace URIs",
                        ));
                    }
                }
            }
        }
        for (prefix, uri) in [
            ("aid", AID),
            ("aid5", AID5),
            ("idml2xml", NS),
            ("ac", "http://ns.acolada.de/InDesignPlugIn/1.0/"),
        ] {
            self.ns.entry(prefix).or_insert(uri);
        }
        Ok(())
    }
    fn index_placements(&mut self, b: &mut Budget) -> Result<()> {
        let mut xml_story: Vec<Option<usize>> = vec![];
        let mut bom = BTreeMap::<usize, (usize, bool)>::new();
        let mut positions = BTreeMap::new();
        let mut preceding_columns = BTreeMap::new();
        let mut frame_layers = BTreeMap::new();
        for frame in &self.source.frames {
            if let Some(layer) = frame
                .layer
                .and_then(|i| self.xml(i.get() as usize).attribute(None, "Name"))
            {
                b.indexes(1)?;
                frame_layers.insert(frame.node, layer);
            }
        }
        for (at, p) in self.source.ordered_nodes.iter().enumerate() {
            let parent = p.parent.map(|x| x.get() as usize);
            self.layers.push(
                frame_layers
                    .get(&p.node)
                    .copied()
                    .or_else(|| parent.and_then(|i| self.layers[i])),
            );
            let name = self.name(at);
            // X027 uses preceding::Column[@Name=...][1], even across nested tables.
            let xml = self.xml(self.src(at));
            if name == "Column"
                && let Some(label) = xml.attribute(None, "Name")
            {
                b.records(1)?;
                preceding_columns.insert(
                    label,
                    xml.attribute(None, "SingleColumnWidth").unwrap_or(""),
                );
            }
            if name == "Cell"
                && let Some(label) = xml.attribute(None, "Name")
            {
                b.work(label.len())?;
                let col = label.split(':').next().unwrap();
                if let Some(&width) = preceding_columns.get(col) {
                    b.indexes(1)?;
                    self.cell_widths.insert(at, width);
                }
            }
            let is_properties = local(self.xml(self.src(at))) == "Properties";
            let is_xml = self.name(at) == "XmlStory";
            let is_story = self.name(at) == "Story";
            if is_properties && let Some(p) = parent {
                b.indexes(1)?;
                self.with_properties.insert(self.src(p));
            }
            if is_story {
                b.indexes(1)?;
                positions.entry(self.src(at)).or_insert(at);
            }
            let story = if is_xml {
                Some(at)
            } else if is_story {
                None
            } else {
                parent.and_then(|p| xml_story[p])
            };
            if let Some(story) = story
                && let Some(p) = parent
                && self.name(p) == "Content"
                && let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } =
                    &self.xml(self.src(at)).kind
            {
                let entry = bom.entry(story).or_default();
                entry.0 = entry.0.saturating_add(value.len());
                entry.1 |= value == "\u{feff}";
            }
            xml_story.push(story);
            if let Some(p) = parent {
                self.children[p].push(at);
            }
        }
        for (at, (len, contains)) in bom {
            if len == 3 && contains {
                b.indexes(1)?;
                self.skip.insert(at);
            }
        }
        self.index_story_references(&xml_story, &positions, b)
    }
    fn index_story_references(
        &mut self,
        xml_story: &[Option<usize>],
        positions: &BTreeMap<usize, usize>,
        b: &mut Budget,
    ) -> Result<()> {
        if self.discard {
            return Ok(());
        }
        let mut targets = BTreeMap::new();
        for r in &self.source.relations {
            if r.kind != RelationKind::XmlContent {
                continue;
            }
            let Some(target) = r.target.map(|t| t.get() as usize) else {
                continue;
            };
            let src = r.source.get() as usize;
            if let Some(tag) = self.tags.get(&src)
                && tag.backing
                && local(self.xml(target)) == "Image"
                && !self.discard
            {
                if let Some(rect) = self.compound.nodes[target].parent {
                    let rect = rect.get() as usize;
                    if local(self.xml(rect)) == "Rectangle" {
                        b.indexes(1)?;
                        if self.backing.insert(rect, src).is_some() {
                            return Err(EngineError::new(
                                "ambiguous_backing_tag",
                                "tagging",
                                "Multiple backing tags for one rectangle",
                            ));
                        }
                    }
                }
            } else if let Some(&position) = positions.get(&target) {
                b.indexes(1)?;
                targets.insert(src, position);
            }
        }
        for (at, owner) in xml_story.iter().enumerate() {
            if let Some(root) = owner
                && !self.skip.contains(root)
                && self.name(at) == "XMLElement"
                && self
                    .xml(self.src(at))
                    .attribute(None, "XMLContent")
                    .is_some_and(|s| !s.is_empty())
            {
                b.indexes(2)?;
                let target = targets.get(&self.src(at)).copied();
                self.references.insert(at, target);
                if let Some(target) = target {
                    self.skip.insert(target);
                }
            }
        }
        Ok(())
    }
    fn index_structures(&mut self, b: &mut Budget) -> Result<()> {
        let n = self.source.ordered_nodes.len();
        for at in 0..n {
            if self.name(at) == "CharacterStyleRange"
                && !self.span_signatures.contains_key(&self.src(at))
            {
                let hash = self.span_signature(at, b)?;
                b.records(1)?;
                self.span_signatures.insert(self.src(at), hash);
            }
        }
        b.indexes(n)?;
        let mut links = vec![0usize; n];
        // X020 has-many-paras is existential: content, break, content in the same scope.
        #[derive(Default, Clone, Copy)]
        struct Sequence {
            text: bool,
            br: bool,
            text_br: bool,
            br_text: bool,
            many: bool,
        }
        impl Sequence {
            fn append(&mut self, r: Self) {
                self.many |= r.many || (self.text_br && r.text) || (self.text && r.br_text);
                self.text_br |= r.text_br || (self.text && r.br);
                self.br_text |= r.br_text || (self.br && r.text);
                self.text |= r.text;
                self.br |= r.br;
            }
        }
        b.indexes(n)?;
        let mut sequences = vec![Sequence::default(); n];
        for at in (0..n).rev() {
            let name = self.name(at);
            let mut seq = Sequence {
                text: name == "Content" || name == "TextVariableInstance",
                br: name == "Br",
                ..Default::default()
            };
            for &c in &self.children[at] {
                if !matches!(
                    self.name(c),
                    "Cell" | "Footnote" | "Story" | "XmlStory" | "TextFrame"
                ) {
                    seq.append(sequences[c]);
                }
            }
            sequences[at] = seq;
            if name == "XMLElement" && seq.many {
                b.indexes(1)?;
                self.multi_tags.insert(self.src(at));
            }
            if name == "Link"
                && self
                    .xml(self.src(at))
                    .attribute(None, "LinkResourceURI")
                    .is_some()
            {
                links[at] += 1;
            }
            if let Some(parent) = self.source.ordered_nodes[at].parent {
                links[parent.get() as usize] =
                    links[parent.get() as usize].saturating_add(links[at]);
            }
            if name == "XMLElement" {
                let mut children = self.children[at]
                    .iter()
                    .copied()
                    .filter(|i| !matches!(self.name(*i), "" | "XMLAttribute" | "Properties"));
                if let Some(c) = children.next()
                    && self.name(c) == "CharacterStyleRange"
                    && children.next().is_none()
                    && self.property(self.src(at), "aid:cstyle", b)?.is_some()
                {
                    b.indexes(1)?;
                    self.sole_span.insert(self.src(at), self.src(c));
                }
            } else if matches!(name, "Rectangle" | "Oval" | "Polygon" | "GraphicLine")
                && links[at] != 1
            {
                let kids = &self.children[at];
                if kids
                    .iter()
                    .any(|c| matches!(self.name(*c), "TextFrame" | "Group"))
                    && !kids.iter().any(|c| {
                        matches!(
                            self.name(*c),
                            "XMLElement" | "EPS" | "PDF" | "WMF" | "Image"
                        )
                    })
                {
                    b.indexes(1)?;
                    self.unwrapped_shapes.insert(at);
                }
            }
        }
        Ok(())
    }
    fn index_paragraph_tags(&mut self, b: &mut Budget) -> Result<()> {
        let n = self.source.ordered_nodes.len();
        if !self.discard {
            for at in 0..n {
                if self.name(at) != "Story" {
                    continue;
                }
                let mut ranges = vec![];
                let mut first = None;
                let mut tagged = false;
                for &child in &self.children[at] {
                    if self.name(child).is_empty() {
                        continue;
                    }
                    if self.name(child) != "ParagraphStyleRange" {
                        first = None;
                        continue;
                    }
                    b.indexes(1)?;
                    ranges.push((child, *first.get_or_insert(child)));
                    let kids = &self.children[child];
                    let mut embedded = kids
                        .iter()
                        .copied()
                        .filter(|&c| self.name(c) == "XMLElement");
                    let Some(tag) = embedded.next() else { continue };
                    if self.multi_tags.contains(&self.src(tag))
                        && kids
                            .iter()
                            .all(|&c| matches!(self.name(c), "" | "Properties" | "XMLElement"))
                    {
                        first = None;
                        ranges.pop();
                        continue;
                    }
                    tagged = true;
                    if embedded.next().is_none()
                        && kids
                            .iter()
                            .all(|&c| matches!(self.name(c), "" | "Properties" | "XMLElement"))
                        && self.children[tag]
                            .iter()
                            .any(|&c| !matches!(self.name(c), "" | "Table" | "XMLAttribute"))
                        && self.property(self.src(tag), "aid:pstyle", b)?.is_none()
                        && self.property(self.src(tag), "aid:cstyle", b)?.is_none()
                    {
                        b.indexes(1)?;
                        self.paragraph_tags.insert(self.src(tag));
                    }
                }
                if tagged {
                    b.indexes(ranges.len())?;
                    self.tagged_stories.extend(ranges);
                }
            }
        }
        Ok(())
    }
    pub(super) fn ancestor(&self, mut at: usize, src: usize, b: &mut Budget) -> Result<usize> {
        loop {
            b.work(1)?;
            if self.src(at) == src {
                return Ok(at);
            }
            at = self.source.ordered_nodes[at]
                .parent
                .ok_or_else(|| {
                    EngineError::new(
                        "invalid_placement",
                        "tagging",
                        "Range not on native placement path",
                    )
                })?
                .get() as usize;
        }
    }
    /// The GenerateTagging gp2 selector tests the selected direct child's own
    /// AppliedCharacterStyle. A HyperlinkTextSource is itself that child.
    fn gp2_candidate(
        &self,
        run: &ResolvedRun,
        cache: &mut BTreeMap<usize, bool>,
        b: &mut Budget,
    ) -> Result<bool> {
        let Some(range) = run.character_range else {
            return Ok(false);
        };
        let at = self.ancestor(run.placement.get() as usize, range.get() as usize, b)?;
        let parent = |i: usize| {
            self.source.ordered_nodes[i]
                .parent
                .map(|v| v.get() as usize)
        };
        let Some(p) = parent(at) else {
            return Ok(false);
        };
        let candidate = if self.name(p) == "HyperlinkTextSource" {
            p
        } else {
            at
        };
        let Some(owner) = parent(candidate) else {
            return Ok(false);
        };
        let eligible_parent = owner == run.paragraph_placement.get() as usize
            || (self.name(owner) == "XMLElement"
                && self.property(self.src(owner), "aid:pstyle", b)?.is_none());
        let source = self.src(candidate);
        Ok(eligible_parent && named_character_style(cache, source, self.xml(source), b)?)
    }
    // ConsolidateParagraphStyleRanges moves a story's terminal break after the story.
    // In reflow mode ExtractTagging selects TextFrame/Story, excluding that sibling.
    pub(super) fn lifted_story_breaks(&self, b: &mut Budget) -> Result<BTreeSet<usize>> {
        let mut result = BTreeSet::new();
        if self.fixed {
            return Ok(result);
        }
        for (story, n) in self.source.ordered_nodes.iter().enumerate() {
            if self.name(story) != "Story"
                || !n.parent.is_some_and(|p| {
                    let frame = p.get() as usize;
                    self.name(frame) == "TextFrame"
                        && self.source.ordered_nodes[frame].parent.is_none()
                })
            {
                continue;
            }
            b.indexes(self.children[story].len())?;
            let mut pending = self.children[story].clone();
            while let Some(i) = pending.pop() {
                b.work(1)?;
                let name = self.name(i);
                if name == "Br" {
                    b.indexes(1)?;
                    result.insert(i);
                    break;
                }
                if matches!(
                    name,
                    "Content"
                        | "PageReference"
                        | "control"
                        | "genAnchor"
                        | "genTable"
                        | "Rectangle"
                        | "GraphicLine"
                        | "Oval"
                        | "Polygon"
                        | "MultiStateObject"
                        | "TextFrame"
                        | "TextVariableInstance"
                        | "tab"
                        | "sep"
                        | "MathToolsML"
                        | "Endnote"
                        | "genFrame"
                        | "Footnote"
                        | "Table"
                        | "Story"
                        | "XmlStory"
                        | "Cell"
                        | "genCell"
                        | "Group"
                ) {
                    break;
                }
                if self.field_exits.contains_key(&i) {
                    break;
                }
                b.indexes(self.children[i].len())?;
                pending.extend(&self.children[i]);
            }
        }
        Ok(result)
    }
    fn index_actions(&mut self, b: &mut Budget) -> Result<()> {
        let mut separated_stories = BTreeSet::new();
        let mut styles = BTreeMap::new();
        b.indexes(self.source.math_tools_fields.len())?;
        let mut field_ranges = vec![None; self.source.math_tools_fields.len()];
        for (p, para) in self.source.paragraphs.iter().enumerate() {
            let mut embedded = false;
            let mut outside = false;
            let mut outside_node = false;
            for (r, range) in para.math_tools_ranges.iter().enumerate() {
                field_ranges[range.field.get() as usize] = Some((p, r));
            }
            for (r, run) in para.runs.iter().enumerate() {
                b.indexes(2)?;
                if run.kind != RunKind::Object
                    || self.name(run.placement.get() as usize) == "XMLElement"
                {
                    let mut at = Some(run.placement.get() as usize);
                    let mut styled = false;
                    while let Some(pos) = at {
                        b.work(1)?;
                        if self.src(pos) == run.paragraph_range.get() as usize {
                            break;
                        }
                        if self.name(pos) == "XMLElement"
                            && self.property(self.src(pos), "aid:pstyle", b)?.is_some()
                        {
                            styled = true;
                            break;
                        }
                        at = self.source.ordered_nodes[pos]
                            .parent
                            .map(|n| n.get() as usize);
                    }
                    embedded |= styled;
                    outside_node |= !styled && run.kind != RunKind::Object;
                    b.work(run.text.len())?;
                    let significant = run.text.chars().any(|c| c != '\u{feff}')
                        || run.kind == RunKind::VariableResult
                        || matches!(&self.xml(run.source_node.get() as usize).kind,XmlNodeKind::ProcessingInstruction{target,..} if target=="ACE");
                    if significant {
                        outside |= self.gp2_candidate(run, &mut styles, b)?;
                        if !styled
                            && let Some(csr) = run.character_range
                            && named_character_style(
                                &mut styles,
                                csr.get() as usize,
                                self.xml(csr.get() as usize),
                                b,
                            )?
                        {
                            b.indexes(1)?;
                            self.styled_prose
                                .insert(run.paragraph_placement.get() as usize);
                        }
                    }
                }
                self.actions
                    .entry(run.placement.get() as usize)
                    .or_default()
                    .push(Action::Run(p, r));
            }
            if embedded && outside {
                b.indexes(1)?;
                self.mixed_tagging.insert(p);
            } else if embedded
                && outside_node
                && (para.end_break.is_some() || para.constituents.len() > 1)
            {
                // Consolidated cp1 content still goes through ac1 and the cleanup
                // pass, but an ineligible out-of-tag node never starts ac6 grouping.
                b.indexes(1)?;
                self.pseudoparas.insert(p);
            }
            if let Some(end) = &para.end_break {
                let mut at = Some(end.placement.get() as usize);
                while let Some(i) = at {
                    b.work(1)?;
                    if self.name(i) == "XMLElement" {
                        break;
                    }
                    if self.name(i) == "Story" {
                        b.indexes(1)?;
                        separated_stories.insert(i);
                        break;
                    }
                    at = self.source.ordered_nodes[i]
                        .parent
                        .map(|v| v.get() as usize);
                }
                b.indexes(2)?;
                self.actions
                    .entry(end.placement.get() as usize)
                    .or_default()
                    .push(Action::Break(p));
            }
        }
        for (index, (field, paragraph)) in self
            .source
            .math_tools_fields
            .iter()
            .zip(field_ranges)
            .enumerate()
        {
            let (actions, placement) = if field.at_owner_exit() {
                (&mut self.field_exits, field.owner_placement)
            } else {
                (&mut self.field_entries, field.field_placement)
            };
            b.indexes(2)?;
            actions
                .entry(placement.get() as usize)
                .or_default()
                .push(FieldAction { index, paragraph });
        }
        self.tagged_stories.retain(|range, _| {
            !self.source.ordered_nodes[*range]
                .parent
                .is_some_and(|v| separated_stories.contains(&(v.get() as usize)))
        });
        Ok(())
    }
    fn span_signature(&self, at: usize, b: &mut Budget) -> Result<[u8; 32]> {
        // X036 compares expanded attribute identities, values and normalized Properties
        // before nested styling. Prefix each field with its byte length to disambiguate.
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut field = |value: &str| {
            hash.update((value.len() as u64).to_be_bytes());
            hash.update(value.as_bytes());
        };
        let attributes = self.xml(self.src(at)).attributes();
        b.indexes(attributes.len())?;
        let mut attrs = vec![];
        for a in attributes {
            let uri = a.name.namespace.as_deref().unwrap_or("");
            if matches!(
                (uri, a.name.local.as_str()),
                ("", "srcpath") | ("http://www.w3.org/XML/1998/namespace", "id") | (NS, "reason")
            ) {
                continue;
            }
            b.work(
                (uri.len() + a.name.local.len() + a.value.len())
                    .saturating_mul(attributes.len().max(1).ilog2() as usize + 1),
            )?;
            attrs.push((uri, a.name.local.as_str(), a.value.as_str()));
        }
        attrs.sort_unstable();
        for (uri, name, value) in attrs {
            field("attribute");
            field(uri);
            field(name);
            field(value);
        }
        for &props in &self.children[at] {
            if self.name(props) != "Properties" {
                continue;
            }
            for &p in &self.children[props] {
                let Some(q) = self.xml(self.src(p)).element_name() else {
                    continue;
                };
                field("property");
                field(q.namespace.as_deref().unwrap_or(""));
                field(&q.local);
                let mut stack = vec![p];
                let mut value = String::new();
                while let Some(i) = stack.pop() {
                    if let XmlNodeKind::Text { value: s } | XmlNodeKind::Cdata { value: s } =
                        &self.xml(self.src(i)).kind
                    {
                        b.work(s.len())?;
                        b.bytes(s.len())?;
                        value.push_str(s);
                    }
                    b.indexes(self.children[i].len())?;
                    stack.extend(self.children[i].iter().rev());
                }
                b.bytes(value.len())?;
                let normalized = value
                    .split([' ', '\t', '\r', '\n'])
                    .filter(|w| !w.is_empty());
                field("words");
                for word in normalized {
                    field(word);
                }
                field("");
            }
        }
        Ok(hash.finalize().into())
    }
    pub(super) fn property(
        &self,
        src: usize,
        key: &str,
        b: &mut Budget,
    ) -> Result<Option<&'a str>> {
        let Some(tag) = self.tags.get(&src) else {
            return Ok(None);
        };
        b.work(tag.attributes.len())?;
        Ok(tag
            .attributes
            .iter()
            .rev()
            .map(|a| self.xml(a.get() as usize))
            .find(|a| a.attribute(None, "Name") == Some(key))
            .and_then(|a| a.attribute(None, "Value")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meters_one_wide_missing_style_lookup_across_many_runs() {
        let name = |local: String| ExpandedName {
            local,
            namespace: None,
            prefix: None,
        };
        let count = 256;
        let attributes = (0..count)
            .map(|i| XmlAttribute {
                name: name(format!("Local{i}")),
                value: "v".into(),
            })
            .collect();
        let xml = XmlNode {
            kind: XmlNodeKind::Element {
                name: name("CharacterStyleRange".into()),
                attributes,
            },
            locator: Locator {
                line: safe(1),
                column: safe(1),
                unit: OffsetUnit::UnicodeScalar,
            },
            parent: None,
            namespace_declarations: vec![],
        };
        let mut cache = BTreeMap::new();
        let mut budget = Budget {
            storage: 4096,
            work: count - 1,
        };
        // Neither selector may perform an uncharged cold miss.
        let miss = named_character_style(&mut cache, 0, &xml, &mut budget);
        assert!(
            miss.is_err(),
            "insufficient work must reject the initial scan"
        );
        assert!(cache.is_empty());
        let runs = 512;
        budget.work = count + 2 * runs;
        for _ in 0..runs {
            // gp2 and styled-prose see the same CSR for each text fragment.
            assert!(!named_character_style(&mut cache, 0, &xml, &mut budget).unwrap());
            assert!(!named_character_style(&mut cache, 0, &xml, &mut budget).unwrap());
        }
        assert!(budget.work <= 2 * runs, "charge the shared attribute scan");
    }
}
