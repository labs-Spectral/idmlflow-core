//! Extract native names and attributes and construct the ordered compatibility tree.
use super::*;

fn validate_ncname(name: &str, b: &mut Budget) -> Result<()> {
    use ::xml::common::{is_name_char, is_name_start_char};
    b.work(name.len())?;
    let mut chars = name.chars();
    if chars
        .next()
        .is_some_and(|c| c != ':' && is_name_start_char(c))
        && chars.all(|c| c != ':' && is_name_char(c))
    {
        Ok(())
    } else {
        Err(EngineError::new(
            "invalid_tag_name",
            "tagging",
            "The extracted XML name is invalid",
        ))
    }
}
pub(super) fn qname(
    prefix: Option<&str>,
    uri: Option<&str>,
    local: &str,
    b: &mut Budget,
) -> Result<ExpandedName> {
    Ok(ExpandedName {
        local: b.string(local)?,
        namespace: uri.map(|v| b.string(v)).transpose()?,
        prefix: prefix.map(|v| b.string(v)).transpose()?,
    })
}
pub(super) fn set(
    n: &mut TaggedNode,
    ns: Option<&str>,
    key: &str,
    value: &str,
    b: &mut Budget,
) -> Result<()> {
    b.records(1)?;
    b.bytes(key.len() + ns.map_or(0, str::len) + 2)?;
    let key = ns.map_or_else(|| key.to_string(), |uri| format!("{{{uri}}}{key}"));
    n.attributes.insert(key, b.string(value)?);
    Ok(())
}
pub(super) fn spelling(id: &str, b: &mut Budget) -> Result<String> {
    b.work(id.len())?;
    b.bytes(id.len().saturating_mul(8))?;
    Ok(crate::names::style_name(id).0)
}
pub(super) fn append_path(path: &mut Option<String>, s: &str, b: &mut Budget) -> Result<()> {
    b.bytes(s.len() + 1)?;
    let p = path.get_or_insert_with(String::new);
    if !p.is_empty() {
        p.push(' ');
    }
    p.push_str(s);
    Ok(())
}
pub(super) struct Output<'a> {
    pub(super) v: &'a View<'a>,
    pub(super) nodes: Vec<TaggedNode>,
    pub(super) active: Vec<(Branch, usize)>,
    pub(super) paths: bool,
    pub(super) merged_paths: BTreeSet<(usize, usize)>,
}
impl Output<'_> {
    fn node(
        &mut self,
        br: Branch,
        para: Option<usize>,
        parent: Option<SafeInteger>,
        b: &mut Budget,
    ) -> Result<usize> {
        let root = br.element == Element::Root;
        let src = match br.element {
            Element::Embedded(i) | Element::Promoted(i) | Element::Character(i) => Some(i),
            Element::Paragraph(_) => Some(self.v.src(br.at)),
            Element::MixedRange(p) => {
                Some(self.v.source.paragraphs[p].paragraph_range.get() as usize)
            }
            Element::Nested(p, r) => Some(
                self.v.source.paragraphs[p].runs[r]
                    .nested
                    .as_ref()
                    .unwrap()
                    .instruction_node
                    .get() as usize,
            ),
            Element::Root => None,
            _ => Some(self.v.src(br.at)),
        };
        let mut n = TaggedNode {
            endnote_owner: None,
            note_text_range: None,
            math_tools_field: None,
            parent,
            source_node: src.map(safe),
            placement: (!root).then(|| safe(br.at)),
            origin: TagOrigin::Generated,
            name: None,
            attributes: BTreeMap::new(),
            namespaces: BTreeMap::new(),
            source_path: None,
            run: None,
        };
        b.records(1)?;
        if self.paths
            && let Some(path) = src.and_then(|i| self.v.compound.nodes[i].source_path.as_deref())
        {
            n.source_path = Some(b.string(path)?);
        }
        let mut property_owners = Vec::new();
        match br.element {
            Element::Embedded(i) | Element::Promoted(i) => {
                n.origin = if matches!(br.element, Element::Embedded(_)) {
                    TagOrigin::Embedded
                } else {
                    TagOrigin::Generated
                };
                if self.v.src(br.at) == i {
                    self.native_attributes(&mut n, i, &["MarkupTag", "srcpath"], b)?;
                    property_owners.push(br.at);
                }
                let tag = self.v.xml(i).attribute(None, "MarkupTag").unwrap_or("");
                let raw = tag.strip_prefix("XMLTag/").unwrap_or(tag);
                b.bytes(raw.len())?;
                let raw = raw.replace("%3a", ":");
                let (prefix, name) = raw
                    .split_once(':')
                    .map_or((None, raw.as_str()), |(p, n)| (Some(p), n));
                let uri = prefix.and_then(|p| self.v.ns.get(p).copied());
                validate_ncname(name, b)?;
                if let Some(prefix) = prefix {
                    validate_ncname(prefix, b)?;
                }
                n.name = Some(qname(prefix.filter(|_| uri.is_some()), uri, name, b)?);
                for attr in &self.v.tags[&i].attributes {
                    let a = self.v.xml(attr.get() as usize);
                    let Some(key) = a.attribute(None, "Name") else {
                        continue;
                    };
                    let value = a.attribute(None, "Value").unwrap_or("");
                    if let Some(prefix) = key.strip_prefix("xmlns:") {
                        b.records(1)?;
                        validate_ncname(prefix, b)?;
                        n.namespaces.insert(b.string(prefix)?, b.string(value)?);
                    } else {
                        let (ns, local) = key
                            .split_once(':')
                            .map_or((None, key), |(p, k)| (self.v.ns.get(p).copied(), k));
                        validate_ncname(local, b)?;
                        set(&mut n, ns, local, value, b)?;
                    }
                }
                if !self.v.multi_tags.contains(&i)
                    && let Some(p) = para
                    && !self.v.mixed_tagging.contains(&p)
                    && !self.v.pseudoparas.contains(&p)
                    && let Some(s) = &self.v.source.paragraphs[p].style
                    && let Some(old) = self.v.property(i, "aid:pstyle", b)?
                {
                    let native = spelling(&s.native_id, b)?;
                    if old != native {
                        set(&mut n, Some(NS), "pstyle-was", old, b)?;
                        set(&mut n, Some(AID), "pstyle", &native, b)?;
                    }
                }
                if self.v.paragraph_tags.contains(&i)
                    && let Some(s) = para.and_then(|p| self.v.source.paragraphs[p].style.as_ref())
                {
                    set(&mut n, Some(AID), "pstyle", &spelling(&s.native_id, b)?, b)?;
                }
                if let Some(&csr) = self.v.sole_span.get(&i)
                    && let Some(id) = self.v.xml(csr).attribute(None, "AppliedCharacterStyle")
                {
                    self.native_attributes(&mut n, csr, &["AppliedCharacterStyle", "srcpath"], b)?;
                    if let Some(&at) = self.v.children[br.at]
                        .iter()
                        .find(|&&at| self.v.src(at) == csr)
                    {
                        property_owners.push(at);
                    }
                    set(&mut n, Some(AID), "cstyle", &spelling(id, b)?, b)?;
                }
                if self.v.property(i, "aid:pstyle", b)?.is_some()
                    && !self.v.multi_tags.contains(&i)
                    && !para.is_some_and(|p| {
                        self.v.mixed_tagging.contains(&p) || self.v.pseudoparas.contains(&p)
                    })
                    && let Some(at) = self.range_ancestor(br.at, "ParagraphStyleRange", b)?
                {
                    self.range_attributes(&mut n, at, "AppliedParagraphStyle", b)?;
                    property_owners.push(at);
                }
                if self.v.property(i, "aid:cstyle", b)?.is_some()
                    && let Some(at) = self.range_ancestor(br.at, "CharacterStyleRange", b)?
                {
                    self.range_attributes(&mut n, at, "AppliedCharacterStyle", b)?;
                    property_owners.push(at);
                }
                if !self.v.paragraph_tags.contains(&i) {
                    set(&mut n, Some(NS), "tag-source", "embedded", b)?;
                }
                if let Some(id) = self.v.xml(i).attribute(None, "Self") {
                    set(&mut n, None, "Self", id, b)?;
                }
                if self.v.tags[&i].sole_cell_child
                    && let Some(parent) = self.v.source.ordered_nodes[br.at].parent
                {
                    self.table_attributes(&mut n, parent.get() as usize, b)?;
                }
            }
            Element::Native => {
                n.origin = TagOrigin::Native;
                if matches!(
                    self.v.name(br.at),
                    "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "WMF"
                ) {
                    property_owners.push(br.at);
                }
                self.native_attributes(&mut n, src.unwrap(), &["srcpath"], b)?;
                if let Some(q) = self.v.xml(src.unwrap()).element_name() {
                    n.name = Some(qname(
                        q.prefix.as_deref(),
                        q.namespace.as_deref(),
                        &q.local,
                        b,
                    )?);
                }
            }
            _ => {
                let name = match br.element {
                    Element::Root => "doc",
                    Element::Separator => "parsep",
                    Element::Structure(name) => {
                        if matches!(name, "genCell" | "genTable") {
                            self.table_attributes(&mut n, br.at, b)?;
                            property_owners.push(br.at);
                            let prior = self.v.xml(self.v.src(br.at)).attribute(Some(NS), "reason");
                            if let Some(reason) = prior {
                                b.bytes(reason.len() + 4)?;
                                set(&mut n, Some(NS), "reason", &format!("{reason} gp7"), b)?;
                            } else {
                                set(&mut n, Some(NS), "reason", "gp7", b)?;
                            }
                        }
                        if name == "div" {
                            set(&mut n, None, "remap", self.v.name(br.at), b)?;
                        }
                        if name == "genFrame" {
                            n.source_path = None;
                            set(&mut n, Some(NS), "elementName", self.v.name(br.at), b)?;
                        }
                        name
                    }
                    Element::MixedRange(p) => {
                        let para = &self.v.source.paragraphs[p];
                        let mut styles = Vec::new();
                        for m in &para.constituents {
                            if let Some(k) = &m.style {
                                b.indexes(1)?;
                                styles.push(spelling(&k.native_id, b)?);
                            }
                        }
                        b.bytes(styles.iter().map(|v| v.len() + 1).sum())?;
                        set(&mut n, None, "AppliedParagraphStyle", &styles.join(";"), b)?;
                        set(
                            &mut n,
                            None,
                            "AppliedParagraphStyleCount",
                            &para.distinct_styles.get().to_string(),
                            b,
                        )?;
                        if let Some(id) = self
                            .v
                            .xml(para.paragraph_range.get() as usize)
                            .attribute(None, "AppliedParagraphStyle")
                        {
                            self.style_metadata(&mut n, id, b)?;
                        }
                        set(&mut n, Some(NS), "reason", "cp2", b)?;
                        n.source_path = None;
                        "ParagraphStyleRange"
                    }
                    Element::Paragraph(p) => {
                        let para = &self.v.source.paragraphs[p];
                        let mixed = para.distinct_styles.get() > 1;
                        if mixed {
                            set(
                                &mut n,
                                None,
                                "AppliedParagraphStyleCount",
                                &para.distinct_styles.get().to_string(),
                                b,
                            )?;
                        }
                        if let Some(id) = self
                            .v
                            .xml(self.v.src(br.at))
                            .attribute(None, "AppliedParagraphStyle")
                        {
                            self.style_metadata(&mut n, id, b)?;
                            set(&mut n, Some(AID), "pstyle", &spelling(id, b)?, b)?;
                        }
                        if self.v.mixed_tagging.contains(&p) {
                            set(&mut n, Some(NS), "reason", "gp2 ac12", b)?;
                        } else if self.v.pseudoparas.contains(&p) {
                            set(&mut n, Some(NS), "reason", "cp1 ac1", b)?;
                        } else {
                            let cp1 = !mixed && para.constituents.len() > 1;
                            // A physical range can span several break-bounded paragraphs.
                            // A MathTools-only continuation has no significant prose of its own.
                            let field_only = !para.math_tools_ranges.is_empty()
                                && para.runs.iter().all(|r| {
                                    r.kind != RunKind::ProcessingInstruction
                                        && r.kind != RunKind::VariableResult
                                        && r.text.trim_matches('\u{feff}').is_empty()
                                });
                            let reason =
                                match (cp1, !field_only && self.v.styled_prose.contains(&br.at)) {
                                    (true, true) => "cp1 gp4 ac13",
                                    (true, false) => "cp1 gp5 ac13",
                                    (false, true) => "gp4 ac13",
                                    (false, false) => "gp5 ac13",
                                };
                            set(&mut n, Some(NS), "reason", reason, b)?;
                            let mut select = |at| -> Result<()> {
                                self.native_attributes(
                                    &mut n,
                                    self.v.src(at),
                                    &["Self", "AppliedParagraphStyle", "srcpath"],
                                    b,
                                )?;
                                b.indexes(1)?;
                                property_owners.push(at);
                                Ok(())
                            };
                            if mixed {
                                select(br.at)?;
                            } else {
                                for m in &para.constituents {
                                    select(m.placement.get() as usize)?;
                                }
                            }
                        }
                        if self.paths && !mixed && para.constituents.len() > 1 {
                            n.source_path = None;
                            for m in &para.constituents {
                                if let Some(s) =
                                    &self.v.compound.nodes[m.source_node.get() as usize].source_path
                                {
                                    append_path(&mut n.source_path, s, b)?;
                                }
                            }
                        }
                        "genPara"
                    }
                    Element::Character(i) => {
                        self.native_attributes(
                            &mut n,
                            i,
                            &["AppliedCharacterStyle", "srcpath"],
                            b,
                        )?;
                        property_owners.push(br.at);
                        if let Some(id) = self.v.xml(i).attribute(None, "AppliedCharacterStyle") {
                            self.style_metadata(&mut n, id, b)?;
                            set(&mut n, Some(AID), "cstyle", &spelling(id, b)?, b)?;
                        }
                        "genSpan"
                    }
                    Element::Nested(p, r) => {
                        let rule = self.v.source.paragraphs[p].runs[r].nested.as_ref().unwrap();
                        set(
                            &mut n,
                            Some(AID),
                            "cstyle",
                            &spelling(&rule.style.native_id, b)?,
                            b,
                        )?;
                        if let Some(lines) = rule.drop_cap_lines {
                            set(&mut n, None, "DropCapLines", &lines.get().to_string(), b)?;
                        }
                        "genSpan"
                    }
                    _ => unreachable!(),
                };
                n.name = Some(qname(Some("idml2xml"), Some(NS), name, b)?);
            }
        }
        if !root
            && let Some(layer) = self.v.layers[br.at]
            && !matches!(br.element, Element::Separator | Element::Nested(..))
        {
            set(&mut n, Some(NS), "layer", layer, b)?;
        }
        if matches!(
            br.element,
            Element::Embedded(_) | Element::Structure("genDoc")
        ) {
            let mut native_parent = self.v.source.ordered_nodes[br.at]
                .parent
                .map(|v| v.get() as usize);
            if matches!(br.element,Element::Embedded(i) if self.v.multi_tags.contains(&i))
                && let Some(range) = native_parent
                && self.v.name(range) == "ParagraphStyleRange"
            {
                native_parent = self.v.source.ordered_nodes[range]
                    .parent
                    .map(|v| v.get() as usize);
            }
            if let Some(p) = native_parent
                && matches!(self.v.name(p), "Story" | "XmlStory")
                && let Some(id) = self.v.xml(self.v.src(p)).attribute(None, "Self")
            {
                set(&mut n, Some(NS), "story", id, b)?;
            }
        }
        let index = self.nodes.len();
        self.nodes.push(n);
        for at in property_owners {
            if self.v.with_properties.contains(&self.v.src(at)) {
                for &child in &self.v.children[at] {
                    b.work(1)?;
                    if self.v.name(child) == "Properties" {
                        self.copy_property_tree(child, index, b)?;
                    }
                }
            }
        }
        Ok(index)
    }
    pub(super) fn path(
        &mut self,
        path: &[Branch],
        para: Option<usize>,
        b: &mut Budget,
    ) -> Result<usize> {
        b.work(path.len())?;
        let mut common = 0;
        for ((previous, node), next) in self.active.iter().zip(path) {
            if previous != next {
                match (previous.element, next.element) {
                    (Element::Character(a), Element::Character(c))
                        if self.v.span_signatures[&a] == self.v.span_signatures[&c] =>
                    {
                        if self.paths
                            && let Some(p) = self.v.compound.nodes[c].source_path.as_deref()
                            && !self.merged_paths.contains(&(*node, c))
                        {
                            b.indexes(1)?;
                            self.merged_paths.insert((*node, c));
                            if let Some(old) = &mut self.nodes[*node].source_path {
                                b.work(old.len())?;
                                if !old.split(' ').any(|s| s == p) {
                                    b.bytes(1 + p.len())?;
                                    old.push(' ');
                                    old.push_str(p);
                                }
                            } else {
                                self.nodes[*node].source_path = Some(b.string(p)?);
                            }
                        }
                    }
                    _ => break,
                }
            }
            common += 1;
        }
        self.active.truncate(common);
        for &br in &path[common..] {
            let parent = self.active.last().map(|(_, n)| safe(*n));
            let index = self.node(br, para, parent, b)?;
            b.indexes(1)?;
            self.active.push((br, index));
        }
        Ok(self.active.last().unwrap().1)
    }
    /// The ac7 XPath union selects both a layer-bearing pstyled child and its
    /// child nodes. Preserve the second occurrence in compatibility only.
    pub(super) fn repeat_promoted_children(
        &mut self,
        at: usize,
        start: usize,
        b: &mut Budget,
    ) -> Result<()> {
        let end = self.nodes.len();
        b.work(end - start)?;
        let Some(inner) = (start..end).find(|&i| {
            self.nodes[i].origin == TagOrigin::Embedded && self.nodes[i].placement == Some(safe(at))
        }) else {
            return Ok(());
        };
        let outer = self.nodes[inner].parent.expect("promoted outer element");
        b.indexes(1)?;
        let mut parents = BTreeMap::from([(safe(inner), outer)]);
        for i in inner + 1..end {
            let n = &self.nodes[i];
            let Some(parent) = n.parent.and_then(|p| parents.get(&p).copied()) else {
                continue;
            };
            b.records(1)?;
            if let Some(q) = &n.name {
                b.bytes(
                    q.local.len()
                        + q.namespace.as_ref().map_or(0, String::len)
                        + q.prefix.as_ref().map_or(0, String::len),
                )?;
            }
            for (key, value) in n.attributes.iter().chain(&n.namespaces) {
                b.records(1)?;
                b.bytes(key.len() + value.len())?;
            }
            b.bytes(n.source_path.as_ref().map_or(0, String::len))?;
            let mut copy = n.clone();
            copy.parent = Some(parent);
            b.indexes(1)?;
            parents.insert(safe(i), safe(self.nodes.len()));
            self.nodes.push(copy);
        }
        self.active.truncate(
            self.active
                .iter()
                .position(|(_, i)| *i == inner)
                .unwrap_or(self.active.len()),
        );
        Ok(())
    }
    pub(super) fn leaf(
        &mut self,
        at: usize,
        path: &[Branch],
        p: usize,
        r: usize,
        b: &mut Budget,
    ) -> Result<()> {
        let run = &self.v.source.paragraphs[p].runs[r];
        if run.kind == RunKind::Object || (run.kind == RunKind::EndNestedStyle && self.v.nested) {
            return Ok(());
        }
        let parent = self.path(path, Some(p), b)?;
        b.records(1)?;
        let mut n = TaggedNode {
            endnote_owner: None,
            note_text_range: None,
            math_tools_field: None,
            parent: Some(safe(parent)),
            placement: Some(safe(at)),
            source_node: Some(run.source_node),
            origin: TagOrigin::Run,
            name: None,
            attributes: BTreeMap::new(),
            namespaces: BTreeMap::new(),
            source_path: None,
            run: Some(TaggedRunRef {
                paragraph: safe(p),
                run: safe(r),
            }),
        };
        let (name, role) = match run.kind {
            RunKind::Tab => (Some("tab"), None),
            RunKind::RightTab => (Some("tab"), Some("right")),
            RunKind::EndNestedStyle => (Some("tab"), Some("end-nested-style")),
            RunKind::FootnoteMarker => (Some("tab"), Some("footnotemarker")),
            RunKind::IndentToHere => (Some("tab"), Some("indent-to-here")),
            RunKind::PageNumber => (Some("control"), Some("hub:page-number")),
            _ => (None, None),
        };
        if let Some(name) = name {
            n.name = Some(qname(Some("idml2xml"), Some(NS), name, b)?);
        }
        if let Some(role) = role {
            set(&mut n, None, "role", role, b)?;
        }
        self.nodes.push(n);
        Ok(())
    }
}
