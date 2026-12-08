//! Apply grouping to extracted siblings. A child can be selected twice by the ac7 union.
//! Keep intermediate edges by index and charge each occurrence when materializing preorder.
use super::*;

const PSTYLE: &str = "{http://ns.adobe.com/AdobeInDesign/4.0/}pstyle";
const CSTYLE: &str = "{http://ns.adobe.com/AdobeInDesign/4.0/}cstyle";
const LAYER: &str = "{http://transpect.io/idml2xml}layer";
const REASON: &str = "{http://transpect.io/idml2xml}reason";
const FRAME: &str = "{http://transpect.io/idml2xml}elementName";

fn copy(n: &TaggedNode, b: &mut Budget) -> Result<TaggedNode> {
    b.records(1)?;
    if let Some(q) = &n.name {
        b.bytes(
            q.local.len()
                + q.namespace.as_ref().map_or(0, String::len)
                + q.prefix.as_ref().map_or(0, String::len),
        )?;
    }
    for (k, v) in n.attributes.iter().chain(&n.namespaces) {
        b.records(1)?;
        b.bytes(k.len() + v.len())?;
    }
    b.bytes(n.source_path.as_ref().map_or(0, String::len))?;
    Ok(n.clone())
}
fn same_name(a: &TaggedNode, z: &TaggedNode, b: &mut Budget) -> Result<bool> {
    let (Some(a), Some(z)) = (&a.name, &z.name) else {
        return Ok(false);
    };
    b.work(
        a.local.len()
            + a.prefix.as_ref().map_or(0, String::len)
            + a.namespace.as_ref().map_or(0, String::len),
    )?;
    Ok(a.local == z.local && a.namespace == z.namespace && a.prefix == z.prefix)
}
fn is_group(n: &TaggedNode) -> bool {
    n.name
        .as_ref()
        .is_some_and(|q| q.namespace.as_deref() == Some(NS) && q.local == "genFrame")
        && n.attributes.get(FRAME).is_some_and(|s| s == "Group")
        && n.attributes.get(LAYER).is_none_or(|s| s != "PrintOnly")
}
fn gp2(n: &TaggedNode) -> bool {
    n.name
        .as_ref()
        .is_some_and(|q| q.namespace.as_deref() == Some(NS) && q.local == "genPara")
        && n.attributes
            .get(REASON)
            .is_some_and(|s| s.split_ascii_whitespace().any(|w| w == "gp2"))
}
fn ac1(n: &TaggedNode) -> bool {
    n.name
        .as_ref()
        .is_some_and(|q| q.namespace.as_deref() == Some(NS) && q.local == "genPara")
        && n.attributes.get(REASON).is_some_and(|s| s == "cp1 ac1")
}
fn additional(n: &TaggedNode, v: &View) -> bool {
    (n.name.is_none()
        && n.source_node.is_some_and(|i| {
            matches!(
                v.xml(i.get() as usize).kind,
                XmlNodeKind::Text { .. } | XmlNodeKind::Cdata { .. }
            ) || n.run.is_some_and(|r| {
                v.source.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize].kind
                    == RunKind::VariableResult
            })
        }))
        || [
            CSTYLE,
            LAYER,
            "{http://transpect.io/idml2xml}story",
            "{http://transpect.io/idml2xml}AppliedCharacterStyle",
        ]
        .iter()
        .any(|k| n.attributes.contains_key(*k))
}
struct Tree {
    nodes: Vec<TaggedNode>,
    children: Vec<Vec<usize>>,
}
impl Tree {
    fn generated(&self, index: usize, local: &str) -> bool {
        self.nodes[index]
            .name
            .as_ref()
            .is_some_and(|q| q.namespace.as_deref() == Some(NS) && q.local == local)
    }
    fn place_anchors(&mut self, b: &mut Budget) -> Result<()> {
        // AutoCorrect.xsl 320–376 moves an anchor-only paragraph immediately after
        // parsep to the beginning of a styled receiver in the same separator group.
        for parent in 0..self.nodes.len() {
            b.work(self.children[parent].len())?;
            if !self.children[parent]
                .iter()
                .any(|&i| self.generated(i, "parsep"))
            {
                continue;
            }
            let children = std::mem::take(&mut self.children[parent]);
            b.indexes(children.len())?;
            let mut at = 0;
            while at < children.len() {
                let sep = children[at];
                self.children[parent].push(sep);
                at += 1;
                if !self.generated(sep, "parsep") || at + 1 >= children.len() {
                    continue;
                }
                let wrapper = children[at];
                if !self.generated(wrapper, "genPara")
                    || self.generated(children[at + 1], "parsep")
                    || self.children[wrapper].is_empty()
                {
                    continue;
                }
                b.work(self.children[wrapper].len())?;
                if !self.children[wrapper].iter().all(|&c| {
                    self.generated(c, "genAnchor")
                        || self.nodes[c].name.as_ref().is_some_and(|q| {
                            q.namespace.is_none()
                                && matches!(
                                    q.local.as_str(),
                                    "ParagraphDestination" | "HyperlinkTextDestination"
                                )
                        })
                }) {
                    continue;
                }
                let group = &children[at + 1..];
                let end = group
                    .iter()
                    .position(|&i| self.generated(i, "parsep"))
                    .unwrap_or(group.len());
                b.indexes(end)?;
                let mut pending = group[..end].to_vec();
                let mut inserted = false;
                while let Some(i) = pending.pop() {
                    b.work(1)?;
                    if self.nodes[i].attributes.contains_key(PSTYLE) {
                        b.indexes(self.children[wrapper].len() + self.children[i].len())?;
                        let mut anchored = self.children[wrapper].clone();
                        anchored.append(&mut self.children[i]);
                        self.children[i] = anchored;
                        inserted = true;
                    } else {
                        b.indexes(self.children[i].len())?;
                        pending.extend(&self.children[i]);
                    }
                }
                // A source anchor without a styled receiver remains reachable.
                if inserted {
                    at += 1;
                }
            }
        }
        Ok(())
    }
    fn range<'a>(
        &self,
        i: usize,
        notes: &BTreeMap<SafeInteger, &'a NativeNote>,
    ) -> Option<&'a NativeNote> {
        let node = &self.nodes[i];
        if node.origin != TagOrigin::Native
            || !node
                .name
                .as_ref()
                .is_some_and(|n| n.namespace.is_none() && n.local == "EndnoteRange")
        {
            return None;
        }
        notes.get(&node.source_node?).copied()
    }
    fn generated_child(
        &mut self,
        parent: usize,
        local: Option<&str>,
        source: SafeInteger,
        placement: Option<SafeInteger>,
        b: &mut Budget,
    ) -> Result<usize> {
        b.records(1)?;
        b.indexes(2)?;
        let i = self.nodes.len();
        self.nodes.push(TaggedNode {
            parent: Some(safe(parent)),
            source_node: Some(source),
            placement,
            endnote_owner: None,
            note_text_range: None,
            math_tools_field: None,
            origin: TagOrigin::Generated,
            name: local.map(|local| ExpandedName {
                local: local.into(),
                namespace: Some(NS.into()),
                prefix: Some("idml2xml".into()),
            }),
            attributes: BTreeMap::new(),
            namespaces: BTreeMap::new(),
            source_path: None,
            run: None,
        });
        self.children.push(vec![]);
        self.children[parent].push(i);
        Ok(i)
    }
    fn endnote_anchors(
        &mut self,
        v: &View,
        notes: &BTreeMap<SafeInteger, &NativeNote>,
        b: &mut Budget,
    ) -> Result<()> {
        for parent in 0..self.nodes.len() {
            b.work(self.children[parent].len())?;
            if !self.children[parent]
                .iter()
                .any(|&c| self.range(c, notes).is_some())
            {
                continue;
            }
            let siblings = std::mem::take(&mut self.children[parent]);
            b.indexes(siblings.len())?;
            for (at, &i) in siblings.iter().enumerate() {
                let adjacent = at
                    .checked_sub(1)
                    .and_then(|n| siblings.get(n))
                    .is_some_and(|&n| self.range(n, notes).is_some())
                    || siblings
                        .get(at + 1)
                        .is_some_and(|&n| self.range(n, notes).is_some());
                if adjacent && self.generated(i, "genPara") && self.children[i].is_empty() {
                    continue;
                }
                self.children[parent].push(i);
                let Some(note) = self.range(i, notes) else {
                    continue;
                };
                let source = note.node;
                let placement = self.nodes[i].placement;
                if self.children[i].is_empty() {
                    // A bare native range can have no enclosing ParagraphStyleRange.
                    // Its note model supplies exact text slices, inline objects and
                    // block boundaries without claiming a paragraph style source.
                    for (block_index, block) in note.blocks.iter().enumerate() {
                        if block_index > 0 {
                            self.generated_child(i, Some("parsep"), source, placement, b)?;
                        }
                        let block_parent = if note.blocks.len() > 1 {
                            self.generated_child(i, Some("genPara"), source, placement, b)?
                        } else {
                            i
                        };
                        for c in &block.content {
                            let leaf = self.generated_child(block_parent, None, c.node, None, b)?;
                            let xml = v.xml(c.node.get() as usize);
                            self.nodes[leaf].note_text_range = c.range;
                            if note.blocks.len() == 1 {
                                self.nodes[leaf].endnote_owner = placement;
                            }
                            if let Some(q) = xml.element_name() {
                                b.bytes(
                                    q.local.len()
                                        + q.namespace.as_ref().map_or(0, String::len)
                                        + q.prefix.as_ref().map_or(0, String::len),
                                )?;
                                self.nodes[leaf].name = Some(q.clone());
                            }
                            self.nodes[leaf].origin = TagOrigin::Native;
                        }
                    }
                }
                // A generated block inside the exact range can retain its
                // enclosing paragraph's placement after historical flattening.
                // Bind it while this owner/child edge is still available.
                for &child in &self.children[i] {
                    if self.generated(child, "genPara") {
                        self.nodes[child].endnote_owner = placement;
                    }
                }
                let separated = self.children[i]
                    .iter()
                    .any(|&c| self.generated(c, "parsep"));
                // A generated paragraph originating above the range is its
                // surrounding paragraph. In the no-separator branch, the
                // anchor precedes the first child of the range within it.
                // A paragraph declared inside the range follows that anchor.
                let receiver = self.children[i]
                    .iter()
                    .copied()
                    .find(|&child| self.generated(child, "genPara"))
                    .filter(|&para| {
                        !self.children[para].is_empty()
                            && (separated
                                || self.nodes[para]
                                    .placement
                                    .zip(placement)
                                    .is_some_and(|(p, range)| p < range))
                    })
                    .unwrap_or(i);
                b.indexes(self.children[receiver].len())?;
                let anchor =
                    self.generated_child(receiver, Some("genAnchor"), source, placement, b)?;
                self.children[receiver].rotate_right(1);
                let id = v
                    .xml(source.get() as usize)
                    .attribute(None, "Self")
                    .unwrap_or("");
                b.bytes(96 + id.len())?;
                self.nodes[anchor].attributes.insert(
                    "{http://www.w3.org/XML/1998/namespace}id".into(),
                    format!("en-{id}"),
                );
                self.nodes[anchor]
                    .attributes
                    .insert("role".into(), "hub:endnote".into());
            }
        }
        Ok(())
    }
    fn group(&mut self, i: usize, pending: &mut Vec<usize>, b: &mut Budget) -> Result<()> {
        let kids = std::mem::take(&mut self.children[i]);
        let mut at = 0;
        while at < kids.len() {
            let first = kids[at];
            if !self.nodes[first].attributes.contains_key(PSTYLE) {
                b.indexes(2)?;
                self.children[i].push(first);
                if !self.children[first].is_empty() {
                    pending.push(first);
                }
                at += 1;
                continue;
            }
            let mut end = at + 1;
            while end < kids.len()
                && self.nodes[kids[end]].attributes.contains_key(PSTYLE)
                && same_name(&self.nodes[first], &self.nodes[kids[end]], b)?
            {
                end += 1;
            }
            let selected = &kids[at..end];
            let last = kids[end - 1];
            let mut path = None;
            let mut content = Vec::new();
            for &k in selected {
                if let Some(p) = &self.nodes[k].source_path {
                    elements::append_path(&mut path, p, b)?;
                }
                b.indexes(self.children[k].len())?;
                content.append(&mut self.children[k]);
            }
            self.nodes[last].source_path = path;
            self.nodes[last]
                .attributes
                .insert(b.string(REASON)?, b.string("ac6")?);
            self.children[last] = content;
            self.children[i].push(last);
            at = end;
        }
        Ok(())
    }
    fn promote(&mut self, i: usize, v: &View, b: &mut Budget) -> Result<()> {
        let mut styled = None;
        for &k in &self.children[i] {
            b.work(1)?;
            if self.nodes[k].attributes.contains_key(PSTYLE) {
                if let Some(prev) = styled
                    && !same_name(&self.nodes[prev], &self.nodes[k], b)?
                {
                    return Ok(());
                }
                styled = Some(k);
            } else if !additional(&self.nodes[k], v) {
                return Ok(());
            }
        }
        let Some(last) = styled else { return Ok(()) };
        let mut outer = copy(&self.nodes[last], b)?;
        let prior = self.nodes[i]
            .attributes
            .get(REASON)
            .map_or("", String::as_str);
        b.bytes(prior.len() + 4)?;
        outer
            .attributes
            .insert(b.string(REASON)?, format!("{prior} ac7"));
        outer.origin = TagOrigin::Generated;
        self.nodes[i] = outer;
        for k in std::mem::take(&mut self.children[i]) {
            if additional(&self.nodes[k], v) {
                b.indexes(1)?;
                self.children[i].push(k);
            }
            if self.nodes[k].attributes.contains_key(PSTYLE) {
                b.indexes(self.children[k].len())?;
                let children = self.children[k].clone();
                self.children[i].extend(children);
            }
        }
        Ok(())
    }
}
fn selected_notes<'a>(
    nodes: &[TaggedNode],
    graph_notes: &'a [NativeNote],
    b: &mut Budget,
) -> Result<BTreeMap<SafeInteger, &'a NativeNote>> {
    let mut notes = BTreeMap::new();
    if !nodes.iter().any(|node| {
        node.origin == TagOrigin::Native
            && node.source_node.is_some()
            && node
                .name
                .as_ref()
                .is_some_and(|name| name.namespace.is_none() && name.local == "EndnoteRange")
    }) {
        return Ok(notes);
    }
    for note in graph_notes {
        if note.kind == NoteKind::Endnote {
            b.indexes(2)?;
            notes.insert(note.node, note);
        }
    }
    Ok(notes)
}

pub(super) fn apply(nodes: Vec<TaggedNode>, v: &View, b: &mut Budget) -> Result<Vec<TaggedNode>> {
    let has_anchor = nodes.iter().any(|n| {
        n.name.as_ref().is_some_and(|q| {
            q.namespace.is_none()
                && matches!(
                    q.local.as_str(),
                    "ParagraphDestination" | "HyperlinkTextDestination"
                )
        })
    });
    let notes = selected_notes(&nodes, &v.source.reference_graph.notes, b)?;
    if !has_anchor && notes.is_empty() && !nodes.iter().any(|n| gp2(n) || ac1(n) || is_group(n)) {
        return Ok(nodes);
    }
    b.indexes(nodes.len().saturating_mul(2))?;
    let mut tree = Tree {
        children: vec![vec![]; nodes.len()],
        nodes,
    };
    for (i, n) in tree.nodes.iter().enumerate() {
        if let Some(p) = n.parent {
            tree.children[p.get() as usize].push(i);
        }
    }
    for i in 0..tree.nodes.len() {
        if gp2(&tree.nodes[i]) {
            let mut pending = vec![i];
            while let Some(p) = pending.pop() {
                tree.group(p, &mut pending, b)?;
            }
        }
        if gp2(&tree.nodes[i]) || ac1(&tree.nodes[i]) {
            tree.promote(i, v, b)?;
        }
    }
    if has_anchor {
        tree.place_anchors(b)?;
    }
    if !notes.is_empty() {
        tree.endnote_anchors(v, &notes, b)?;
    }
    let mut stack = vec![(0, None)];
    let mut result: Vec<TaggedNode> = vec![];
    let mut last_child = BTreeMap::<usize, usize>::new();
    while let Some((i, parent)) = stack.pop() {
        b.work(1)?;
        let n = &tree.nodes[i];
        if is_group(n) && tree.children[i].len() == 1 {
            stack.push((tree.children[i][0], parent));
            continue;
        }
        if tree.range(i, &notes).is_some() {
            b.indexes(tree.children[i].len())?;
            stack.extend(tree.children[i].iter().rev().map(|&child| (child, parent)));
            continue;
        }
        // Join native spans that become adjacent only after AutoCorrect regrouping.
        let join = parent
            .and_then(|p| last_child.get(&p).copied())
            .filter(|&last| {
                n.attributes.contains_key(CSTYLE)
                    && result[last].attributes.contains_key(CSTYLE)
                    && n.source_node
                        .and_then(|s| v.span_signatures.get(&(s.get() as usize)))
                        .is_some_and(|sig| {
                            result[last]
                                .source_node
                                .and_then(|s| v.span_signatures.get(&(s.get() as usize)))
                                == Some(sig)
                        })
            });
        let index = if let Some(last) = join {
            if let Some(path) = &n.source_path {
                elements::append_path(&mut result[last].source_path, path, b)?;
            }
            last
        } else {
            let mut node = copy(n, b)?;
            node.parent = parent.map(safe);
            let index = result.len();
            result.push(node);
            if let Some(p) = parent {
                b.indexes(1)?;
                last_child.insert(p, index);
            }
            index
        };
        for &child in tree.children[i].iter().rev() {
            if join.is_some()
                && tree.nodes[child]
                    .name
                    .as_ref()
                    .is_some_and(|q| q.namespace.is_none() && q.local == "Properties")
            {
                continue;
            }
            b.indexes(1)?;
            stack.push((child, Some(index)));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod reference_tests {
    use super::*;
    fn node(local: &str, namespace: Option<&str>) -> TaggedNode {
        TaggedNode {
            endnote_owner: None,
            note_text_range: None,
            math_tools_field: None,
            parent: None,
            placement: None,
            source_node: None,
            origin: TagOrigin::Native,
            name: Some(ExpandedName {
                namespace: namespace.map(str::to_owned),
                local: local.into(),
                prefix: None,
            }),
            attributes: Default::default(),
            namespaces: Default::default(),
            source_path: None,
            run: None,
        }
    }
    #[test]
    fn moves_only_the_anchor_paragraph_after_a_separator_into_the_next_styled_container() {
        let mut tree = Tree {
            nodes: vec![
                node("Story", None),
                node("parsep", Some(NS)),
                node("genPara", Some(NS)),
                node("ParagraphDestination", None),
                node("link", Some(NS)),
                node("genPara", Some(NS)),
                node("Content", None),
            ],
            children: vec![
                vec![1, 2, 4],
                vec![],
                vec![3],
                vec![],
                vec![5],
                vec![6],
                vec![],
            ],
        };
        tree.nodes[5]
            .attributes
            .insert(PSTYLE.into(), "Body".into());
        let mut b = Budget {
            storage: 100_000,
            work: 100_000,
        };
        tree.place_anchors(&mut b).unwrap();
        assert_eq!(tree.children[0], [1, 4]);
        assert_eq!(tree.children[5], [3, 6]);
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn excluded_endnotes_consume_no_tagging_index_budget() {
        let note = NativeNote {
            node: safe(7),
            kind: NoteKind::Endnote,
            blocks: vec![],
            author: None,
            created: None,
            modified: None,
        };
        let mut budget = Budget {
            storage: 0,
            work: 64,
        };
        assert!(
            selected_notes(&[], &[note], &mut budget)
                .unwrap()
                .is_empty()
        );
    }
}
