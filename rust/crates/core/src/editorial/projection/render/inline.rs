use super::*;
#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineGroup {
    Xml {
        node: SafeInteger,
        occurrence: Option<SafeInteger>,
    },
    Link(SafeInteger),
}
#[derive(Default)]
struct InlineFlow {
    groups: Vec<(InlineGroup, Vec<Value>)>,
    values: Vec<Value>,
}
enum Part {
    Inline(Vec<Value>),
    Block(Value),
}
#[derive(Clone, Copy)]
pub(super) enum CharacterSource<'a> {
    Run(&'a str),
    /// The resource may render as an Image or as visible placeholder prose.
    Graphic,
}
impl<'a> Renderer<'a> {
    pub(super) fn prose(&mut self, text: &str, literal: bool) -> Result<Vec<Value>> {
        let breaks = text
            .chars()
            .filter(|&c| c == ' ' || !literal && matches!(c, '\n' | '\u{2028}'))
            .count();
        spend(
            &mut self.left,
            text.len()
                .saturating_add((2 * breaks + 1).saturating_mul(96)),
        )?;
        if literal {
            return Ok(pandoc::prose(text));
        }
        let mut out = vec![];
        let mut from = 0;
        for (i, c) in text.char_indices() {
            if matches!(c, ' ' | '\n' | '\u{2028}') {
                if from < i {
                    out.push(tag("Str", text[from..i].into()));
                }
                out.push(leaf(match c {
                    ' ' => "Space",
                    '\n' => "SoftBreak",
                    _ => "LineBreak",
                }));
                from = i + c.len_utf8();
            }
        }
        if from < text.len() {
            out.push(tag("Str", text[from..].into()));
        }
        Ok(out)
    }
    pub(super) fn attrs(&self, roles: &[String], id: Option<&str>) -> Value {
        tuple!(id.unwrap_or(""), json!(roles), tuple!())
    }
    fn raw(&self, source: &SourceRef, format: &str, version: &str) -> Result<()> {
        let t = &self.prep.public.target;
        let admitted = capabilities::raw_compatible(t.format, format);
        if !admitted
            || !t
                .raw_contracts
                .iter()
                .any(|x| x.format == format && x.adapter_version == version)
        {
            return Err(at(
                "invalid_pandoc_relation",
                "Raw projection requires a matching target adapter format and version",
                source,
            ));
        }
        Ok(())
    }
    pub(super) fn math_inline(&mut self, i: usize) -> Result<Value> {
        let x = &self.math[self.order[i]];
        spend(&mut self.left, 160 + x.tex.len())?;
        Ok(tag(
            "Math",
            tuple!(
                leaf(match x.occurrence.mode {
                    MathDisplay::Block => "DisplayMath",
                    MathDisplay::Inline => "InlineMath",
                }),
                x.tex.as_str()
            ),
        ))
    }
    pub(super) fn field_inlines(&mut self, request: usize) -> Result<Vec<Value>> {
        let occurrence = &self.prep.public.math_requests[request].occurrence;
        let mut inline = vec![self.math_inline(request)?];
        if let Some(rule) = occurrence
            .resolved_field
            .and_then(|f| self.m.math_field_rules.get(&f))
        {
            inline = self.character(
                &self.m.profile.rules[idx(*rule)],
                occurrence.owner,
                CharacterSource::Run(""),
                inline,
                &occurrence.source,
            )?;
        }
        Ok(inline)
    }
    pub(super) fn target_id(&self, node: SafeInteger) -> Result<&str> {
        self.s
            .native
            .attr(node, "Self")
            .or_else(|| {
                self.e
                    .resolved
                    .reference_graph
                    .nodes
                    .get(&node)
                    .map(|r| r.identity.as_str())
            })
            .ok_or_else(|| invalid("Missing native anchor identity"))
    }
    fn link_edge(&self, pos: SafeInteger) -> Option<&'a ReferenceEdge> {
        self.s.parents(pos).map(|p| self.s.node(p)).find_map(|n| {
            self.edges
                .get(self.item_links.get(&n).unwrap_or(&n))
                .copied()
                .filter(|e| e.usage == ReferenceUse::Hyperlink)
        })
    }
    pub(super) fn link(&mut self, pos: SafeInteger, mut v: Vec<Value>) -> Result<Vec<Value>> {
        let edge = self.link_edge(pos);
        if let Some(edge) = edge {
            if self.link_policy.is_some() {
                // Keep source provenance until the complete AST's actual anchors are known.
                if !links::visible_label(&v, &mut self.left)? {
                    return Ok(v);
                }
                spend(&mut self.left, 192)?;
                let mut link = tag("Link", tuple!(attr(), arr(v), tuple!("", "")));
                link["idmlSource"] = edge.source.get().into();
                return Ok(vec![link]);
            }
            let bytes = match &edge.target {
                ReferenceTarget::Internal { node } => 1 + self.target_id(*node)?.len(),
                ReferenceTarget::External { href, .. } => href.len(),
                _ => 0,
            };
            spend(&mut self.left, 160 + bytes)?;
            let href = match &edge.target {
                ReferenceTarget::Internal { node } => {
                    self.internal_targets.insert(*node);
                    format!("#{}", self.target_id(*node)?)
                }
                ReferenceTarget::External { href, .. } if !href.is_empty() => href.clone(),
                _ => {
                    return Err(at(
                        "unresolved_pandoc_link",
                        "Unresolved native hyperlink",
                        &self.e.resolved.reference_graph.nodes[&edge.source].source,
                    ));
                }
            };
            v = vec![tag("Link", tuple!(attr(), arr(v), tuple!(href, "")))];
        }
        Ok(v)
    }
    fn inline_groups(&mut self, pos: SafeInteger) -> Result<Vec<InlineGroup>> {
        let link = self.link_edge(pos).map(|edge| edge.source);
        let link_place = link.and_then(|source| {
            self.s.parents(pos).find(|&p| {
                let n = self.s.node(p);
                n == source || self.item_links.get(&n) == Some(&source)
            })
        });
        if !self.e.profile.keep_source_tagging {
            return Ok(link_place.map(InlineGroup::Link).into_iter().collect());
        }
        let mut groups = vec![];
        let mut inside_paragraph = true;
        let mut placed_link = false;
        for node in self.s.physical_parents(self.s.node(pos)) {
            if let Some(place) = link_place.filter(|&p| self.s.node(p) == node) {
                spend(&mut self.left, 64)?;
                groups.push(InlineGroup::Link(place));
                placed_link = true;
            }
            if self.s.native.name(node) == "ParagraphStyleRange" {
                inside_paragraph = false;
            }
            if inside_paragraph && self.s.tags.contains_key(&node) {
                spend(&mut self.left, 64)?;
                let occurrence = self.s.anchor(pos, node).or_else(|| {
                    self.s.parents(pos).find(|&p| {
                        matches!(self.s.native.name(self.s.node(p)), "Story" | "XmlStory")
                    })
                });
                groups.push(InlineGroup::Xml { node, occurrence });
            }
            if !inside_paragraph && (placed_link || link_place.is_none()) {
                break;
            }
        }
        // A relocated native item can be reached through a placed parent outside its physical subtree.
        if let Some(place) = link_place.filter(|_| !placed_link) {
            groups.push(InlineGroup::Link(place));
        }
        groups.reverse();
        Ok(groups)
    }
    fn close_inlines(&mut self, flow: &mut InlineFlow, keep: usize) -> Result<()> {
        while flow.groups.len() > keep {
            let (group, mut parent) = flow.groups.pop().unwrap();
            let children = std::mem::take(&mut flow.values);
            match group {
                InlineGroup::Xml { node, .. } => {
                    parent.push(tag("Span", tuple!(self.tag_attrs(node)?, arr(children))))
                }
                InlineGroup::Link(place) => parent.extend(self.link(place, children)?),
            }
            flow.values = parent;
        }
        Ok(())
    }
    fn append_inlines(
        &mut self,
        pos: SafeInteger,
        values: Vec<Value>,
        flow: &mut InlineFlow,
    ) -> Result<()> {
        let path = self.inline_groups(pos)?;
        let keep = flow
            .groups
            .iter()
            .map(|(g, _)| g)
            .zip(&path)
            .take_while(|(a, b)| a == b)
            .count();
        self.close_inlines(flow, keep)?;
        for group in path.into_iter().skip(keep) {
            spend(&mut self.left, 80)?;
            flow.groups.push((group, std::mem::take(&mut flow.values)));
        }
        flow.values.extend(values);
        Ok(())
    }
    pub(super) fn tag_attrs(&mut self, n: SafeInteger) -> Result<Value> {
        let mut id = "";
        let mut classes = vec![];
        let mut attrs = vec![];
        if let Some(name) = self.s.native.attr(n, "MarkupTag") {
            spend(&mut self.left, 128 + name.len())?;
            attrs.push(tuple!("data-idml-tag", name));
        }
        for &a in &self.s.tags[&n].attributes {
            if let (Some(k), Some(x)) = (
                self.s.native.attr(a, "Name"),
                self.s.native.attr(a, "Value"),
            ) {
                spend(&mut self.left, k.len() + x.len() + 128)?;
                match k {
                    "id" | "xml:id" => id = x,
                    "class" => classes.extend(x.split_whitespace()),
                    _ => attrs.push(tuple!(k, x)),
                }
            }
        }
        Ok(tuple!(id, json!(classes), arr(attrs)))
    }
    pub(super) fn character(
        &mut self,
        rule: &MappingRule,
        pos: SafeInteger,
        input: CharacterSource<'_>,
        v: Vec<Value>,
        source: &SourceRef,
    ) -> Result<Vec<Value>> {
        use MappingTarget::*;
        let error = |message: &str| at("invalid_pandoc_relation", message, source);
        let literal = || match input {
            CharacterSource::Run(text)
                if v.iter().all(|x| {
                    matches!(
                        x["t"].as_str(),
                        Some("Str" | "Space" | "SoftBreak" | "LineBreak")
                    )
                }) =>
            {
                Ok(text)
            }
            _ => Err(error(
                "Literal or whitespace target would discard native inline structure",
            )),
        };
        spend(
            &mut self.left,
            160 + rule.roles.iter().map(String::len).sum::<usize>(),
        )?;
        let mut values = match &rule.target {
            Neutral | Str => v,
            Emph | Strong | Underline | Strikeout | Superscript | Subscript | SmallCaps => {
                vec![tag(
                    match rule.target {
                        Emph => "Emph",
                        Strong => "Strong",
                        Underline => "Underline",
                        Strikeout => "Strikeout",
                        Superscript => "Superscript",
                        Subscript => "Subscript",
                        _ => "SmallCaps",
                    },
                    arr(v),
                )]
            }
            Quoted { quote_type } => vec![tag(
                "Quoted",
                tuple!(
                    leaf(match quote_type {
                        QuoteType::DoubleQuote => "DoubleQuote",
                        QuoteType::SingleQuote => "SingleQuote",
                    }),
                    arr(v)
                ),
            )],
            Code => vec![tag("Code", tuple!(attr(), literal()?))],
            Span => {
                return Ok(vec![tag(
                    "Span",
                    tuple!(self.attrs(&rule.roles, None), arr(v)),
                )]);
            }
            RawInline {
                format,
                adapter_version,
            } => {
                let text = literal()?;
                self.raw(source, format, adapter_version)?;
                vec![tag("RawInline", tuple!(format.as_str(), text))]
            }
            Space | LineBreak | SoftBreak => {
                let text = literal()?;
                if text.is_empty() || !text.chars().all(char::is_whitespace) {
                    return Err(error("A whitespace mapping requires native whitespace"));
                }
                vec![leaf(match rule.target {
                    Space => "Space",
                    LineBreak => "LineBreak",
                    _ => "SoftBreak",
                })]
            }
            Cite { citation_attribute } => {
                let key = self
                    .s
                    .physical_parents(self.s.node(pos))
                    .find_map(|n| {
                        self.s
                            .xml_attr(n, citation_attribute)
                            .or_else(|| self.s.native.attr(n, citation_attribute))
                    })
                    .filter(|k| !k.trim().is_empty())
                    .ok_or_else(|| {
                        error("Citation identifier is missing at the source occurrence")
                    })?;
                spend(&mut self.left, 320 + key.len())?;
                let citation = json!({"citationId":key,"citationPrefix":[],"citationSuffix":[],"citationMode":{"t":"NormalCitation"},"citationNoteNum":0,"citationHash":0});
                vec![tag("Cite", tuple!(tuple!(citation), arr(v)))]
            }
            Link | Note | Image | Math => {
                let contains = |name: &str| v.iter().any(|n| n["t"] == name);
                let related = match rule.target {
                    Link => self.link_edge(pos).is_some() || contains("Link"),
                    Note => contains("Note"),
                    Image => matches!(input, CharacterSource::Graphic),
                    _ => contains("Math"),
                };
                if !related {
                    return Err(error(
                        "Mapped inline requires its native source relationship",
                    ));
                }
                v
            }
            _ => return Err(error("Unexpected block target in a character range")),
        };
        if !rule.roles.is_empty() {
            values = vec![tag(
                "Span",
                tuple!(self.attrs(&rule.roles, None), arr(values)),
            )];
        }
        Ok(values)
    }
    fn run(&mut self, i: usize, r: &MappedRun) -> Result<Part> {
        let p = &self.e.paragraphs[idx(self.m.paragraphs[i].paragraph)];
        let native = &p.runs[idx(r.run)];
        let mut input = CharacterSource::Run(&r.text);
        let mut v = if native.kind == RunKind::Object {
            let pos = native.placement;
            let n = native.source_node;
            if let Some(&eq) = self.wmf.get(&pos) {
                vec![self.math_inline(eq)?]
            } else if let Some(&ti) = self.tables.get(&n) {
                let mut table = self.table(ti, pos)?;
                for &ri in &r.rules {
                    let rule = &self.m.profile.rules[idx(ri)];
                    if rule.target != MappingTarget::Neutral {
                        return Err(at(
                            "invalid_pandoc_relation",
                            "Character mapping cannot be applied to a native table",
                            &native.source,
                        ));
                    }
                    self.add_classes(&mut table, &rule.roles)?;
                }
                return Ok(Part::Block(table));
            } else if self.figures.contains_key(&pos) {
                let media = &self.figures[&pos];
                let mapped_inline = r
                    .rules
                    .iter()
                    .any(|&ri| self.m.profile.rules[idx(ri)].target == MappingTarget::Image);
                let anchored_inline = self
                    .s
                    .child(n, "AnchoredObjectSetting")
                    .and_then(|setting| self.s.native.attr(setting, "AnchoredPosition"))
                    == Some("InlinePosition");
                if (mapped_inline || anchored_inline)
                    && media.len() == 1
                    && self.prep.public.resources[media[0]].caption_node.is_none()
                    && self
                        .rule(i)
                        .is_none_or(|b| b.target != MappingTarget::Figure)
                {
                    input = CharacterSource::Graphic;
                    self.image_content(media[0], self.s.native.attr(n, "Self"))?
                } else {
                    return Ok(Part::Block(self.figure(pos, &r.rules)?));
                }
            } else {
                match self.s.native.name(n) {
                    "Footnote" | "Endnote" => {
                        let edge = self
                            .edges
                            .get(&n)
                            .ok_or_else(|| self.error(i, "Missing note call relationship"))?;
                        let ReferenceTarget::Internal { node } = edge.target else {
                            return Err(self.error(i, "Missing note destination"));
                        };
                        let target = if node == n {
                            pos
                        } else {
                            self.unique_placement(node, i)?
                        };
                        let body = self.blocks(Scope::Body(target))?;
                        if body.is_empty() {
                            return Err(self.error(i, "Missing selected note body"));
                        }
                        vec![tag("Note", arr(body))]
                    }
                    "ParagraphDestination" | "HyperlinkTextDestination" => {
                        let mut anchor = tag(
                            "Span",
                            tuple!(self.attrs(&[], Some(self.target_id(n)?)), tuple!()),
                        );
                        if self.link_policy.is_some() {
                            spend(&mut self.left, 64)?;
                            anchor["idmlAnchor"] = n.get().into();
                        }
                        vec![anchor]
                    }
                    "TextFrame" | "Group" | "Rectangle" | "Polygon" | "Oval" | "GraphicLine"
                    | "PageReference" => vec![],
                    _ => return Err(self.error(i, "Unsupported native anchored object")),
                }
            }
        } else {
            match native.kind {
                RunKind::EndNestedStyle
                | RunKind::FootnoteMarker
                | RunKind::ProcessingInstruction => vec![],
                _ => self.prose(&r.text, native.kind == RunKind::VariableResult)?,
            }
        };
        for &ri in &r.rules {
            let rule = &self.m.profile.rules[idx(ri)];
            v = self.character(rule, native.placement, input, v, &native.source)?;
        }
        Ok(Part::Inline(v))
    }
    fn add_classes(&mut self, block: &mut Value, roles: &[String]) -> Result<()> {
        let classes = block["c"][0][1]
            .as_array_mut()
            .expect("native Table/Figure attributes");
        for role in roles {
            if !classes.iter().any(|v| v == role) {
                spend(&mut self.left, 32 + role.len())?;
                classes.push(role.as_str().into());
            }
        }
        Ok(())
    }
    fn mapped_native_block(&mut self, i: usize, mut node: Value, neutral: bool) -> Result<Value> {
        use MappingTarget::*;
        let Some(rule) = self.rule(i).filter(|_| !neutral) else {
            return Ok(node);
        };
        match &rule.target {
            Table if node["t"] != "Table" => return Err(self.error(i, "Missing native table")),
            Figure if node["t"] != "Figure" => return Err(self.error(i, "Missing native figure")),
            Table | Figure | Neutral | Para | Plain | NativeList | OrderedList | BulletList => {
                self.add_classes(&mut node, &rule.roles)?
            }
            Div | BlockQuote => {
                if rule.target == BlockQuote {
                    node = tag("BlockQuote", tuple!(node));
                }
                if rule.target == Div || !rule.roles.is_empty() {
                    spend(
                        &mut self.left,
                        128 + rule.roles.iter().map(String::len).sum::<usize>(),
                    )?;
                    node = tag("Div", tuple!(self.attrs(&rule.roles, None), tuple!(node)));
                }
            }
            _ => {
                return Err(
                    self.error(i, "Paragraph target cannot contain the native object block")
                );
            }
        }
        Ok(node)
    }
    fn unique_placement(&self, node: SafeInteger, i: usize) -> Result<SafeInteger> {
        let mut positions = self
            .s
            .occurrences
            .get(&node)
            .into_iter()
            .flatten()
            .filter(|p| self.m.selected_placements.binary_search(p).is_ok());
        let pos = positions
            .next()
            .copied()
            .ok_or_else(|| self.error(i, "Missing target placement"))?;
        if positions.next().is_some() {
            return Err(self.error(i, "Ambiguous repeated target placement"));
        }
        Ok(pos)
    }
    fn block(
        &mut self,
        i: usize,
        inline: Vec<Value>,
        literal: &str,
        neutral: bool,
    ) -> Result<Value> {
        use MappingTarget::*;
        let rule = self.rule(i);
        let target = if neutral {
            &Para
        } else {
            rule.map_or(&Para, |r| &r.target)
        };
        let roles = if neutral {
            &[][..]
        } else {
            rule.map_or(&[][..], |r| r.roles.as_slice())
        };
        let p = &self.e.paragraphs[idx(self.m.paragraphs[i].paragraph)];
        let source = self.s.node(p.placement);
        let id = self
            .s
            .native
            .attr(source, "id")
            .or_else(|| self.s.xml_attr(source, "id"));
        spend(
            &mut self.left,
            128 + id.map_or(0, str::len) + roles.iter().map(|s| s.len() + 32).sum::<usize>(),
        )?;
        if matches!(target, CodeBlock | RawBlock { .. } | HorizontalRule)
            && inline.iter().any(|x| {
                !matches!(
                    x["t"].as_str(),
                    Some("Str" | "Space" | "SoftBreak" | "LineBreak")
                )
            })
        {
            return Err(self.error(i, "Literal block would discard native inline structure"));
        }
        let attrs = self.attrs(roles, id);
        let basic = |v| tag("Para", arr(v));
        let node = match target {
            Neutral | Para | NativeList | OrderedList | BulletList => basic(inline),
            Plain => tag("Plain", arr(inline)),
            Header { level } => return Ok(tag("Header", tuple!(*level, attrs, arr(inline)))),
            BlockQuote => tag("BlockQuote", tuple!(basic(inline))),
            Div => return Ok(tag("Div", tuple!(attrs, tuple!(basic(inline))))),
            LineBlock => {
                let mut lines = vec![];
                let mut line = vec![];
                for v in inline {
                    if matches!(v["t"].as_str(), Some("LineBreak" | "SoftBreak")) {
                        lines.push(arr(std::mem::take(&mut line)));
                    } else {
                        line.push(v);
                    }
                }
                lines.push(arr(line));
                tag("LineBlock", arr(lines))
            }
            CodeBlock => return Ok(tag("CodeBlock", tuple!(attrs, literal))),
            RawBlock {
                format,
                adapter_version,
            } => {
                self.raw(&p.source, format, adapter_version)?;
                tag("RawBlock", tuple!(format.as_str(), literal))
            }
            HorizontalRule => {
                if !literal.trim().is_empty() {
                    return Err(self.error(i, "HorizontalRule cannot discard authored text"));
                }
                leaf("HorizontalRule")
            }
            DefinitionList { .. } | Table | Figure => {
                return Err(
                    self.error(i, "Block mapping requires its explicit native relationship")
                );
            }
            _ => return Err(self.error(i, "Invalid paragraph target")),
        };
        if roles.is_empty() && id.is_none() {
            Ok(node)
        } else {
            Ok(tag("Div", tuple!(attrs, tuple!(node))))
        }
    }
    pub(super) fn caption_fragment(
        &mut self,
        i: usize,
        from: usize,
        to: usize,
    ) -> Result<Vec<Value>> {
        let mut blocks = vec![];
        let mut flow = InlineFlow::default();
        for run in &self.m.paragraphs[i].runs[from..to] {
            match self.run(i, run)? {
                Part::Inline(v) => {
                    let pos = self.e.paragraphs[idx(self.m.paragraphs[i].paragraph)].runs
                        [idx(run.run)]
                    .placement;
                    self.append_inlines(pos, v, &mut flow)?;
                }
                Part::Block(b) => {
                    self.close_inlines(&mut flow, 0)?;
                    if !flow.values.is_empty() {
                        blocks.push(tag("Para", arr(std::mem::take(&mut flow.values))));
                    }
                    blocks.push(b);
                }
            }
        }
        self.close_inlines(&mut flow, 0)?;
        if !flow.values.is_empty() {
            blocks.push(tag("Para", arr(flow.values)));
        }
        Ok(blocks)
    }
    pub(super) fn para(&mut self, i: usize, neutral: bool) -> Result<Vec<Value>> {
        let mp = &self.m.paragraphs[i];
        let ep = &self.e.paragraphs[idx(mp.paragraph)];
        let mut flow = InlineFlow::default();
        let mut literal = String::new();
        let mut blocks = vec![];
        if let Some(ListMarker {
            disposition: MarkerDisposition::Materialized { label, rule },
            placement,
            ..
        }) = self.markers.get(&i).copied()
        {
            let mut v = self.prose(label, true)?;
            if let Some(ri) = rule {
                v = self.character(
                    &self.m.profile.rules[idx(*ri)],
                    *placement,
                    CharacterSource::Run(label),
                    v,
                    &ep.source,
                )?;
            }
            literal.push_str(label);
            flow.values.extend(v);
        }
        let mut fields = mp
            .math_fields
            .iter()
            .filter_map(|f| self.math_by_field.get(f).copied())
            .collect::<Vec<_>>();
        fields.sort_by_key(|&i| self.prep.public.math_requests[i].occurrence.boundary);
        let mut fields = fields.into_iter().peekable();
        for (j, run) in mp
            .runs
            .iter()
            .map(Some)
            .chain(std::iter::once(None))
            .enumerate()
        {
            if self.caption_runs.contains(&(i, j)) {
                continue;
            }
            let pos = run.map(|r| ep.runs[idx(r.run)].placement);
            while let Some(&fi) = fields.peek() {
                let occ = &self.prep.public.math_requests[fi].occurrence;
                if pos.is_some_and(|p| p < occ.boundary) {
                    break;
                }
                fields.next();
                if self.rule(i).is_some_and(|r| {
                    matches!(
                        r.target,
                        MappingTarget::CodeBlock
                            | MappingTarget::RawBlock { .. }
                            | MappingTarget::HorizontalRule
                    )
                }) {
                    return Err(self.error(i, "Literal block cannot absorb mathematics"));
                }
                let math = self.field_inlines(fi)?;
                self.append_inlines(occ.owner, math, &mut flow)?;
            }
            let Some(run) = run else { break };
            if ep.runs[idx(run.run)].kind == RunKind::Object
                && self.rule(i).is_some_and(|r| {
                    matches!(
                        r.target,
                        MappingTarget::CodeBlock
                            | MappingTarget::RawBlock { .. }
                            | MappingTarget::HorizontalRule
                    )
                })
            {
                return Err(self.error(i, "Literal block cannot absorb a native object"));
            }
            spend(&mut self.left, run.text.len())?;
            literal.push_str(&run.text);
            match self.run(i, run)? {
                Part::Inline(v) => {
                    self.append_inlines(ep.runs[idx(run.run)].placement, v, &mut flow)?
                }
                Part::Block(v) => {
                    self.close_inlines(&mut flow, 0)?;
                    if !flow.values.is_empty() {
                        blocks.push(self.block(
                            i,
                            std::mem::take(&mut flow.values),
                            &literal,
                            neutral,
                        )?);
                    }
                    literal.clear();
                    blocks.push(self.mapped_native_block(i, v, neutral)?);
                }
            }
        }
        self.close_inlines(&mut flow, 0)?;
        if !flow.values.is_empty() || blocks.is_empty() {
            blocks.push(self.block(i, flow.values, &literal, neutral)?);
        }
        Ok(blocks)
    }
}
