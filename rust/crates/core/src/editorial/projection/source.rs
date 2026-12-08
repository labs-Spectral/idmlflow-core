//! Placement ancestry is distinct from physical compound ancestry when stories are placed twice.
use super::*;
pub(super) struct Source<'a> {
    pub native: Native<'a>,
    pub resolved: &'a ResolvedSource,
    pub children: Vec<Vec<SafeInteger>>,
    pub occurrences: BTreeMap<SafeInteger, Vec<SafeInteger>>,
    pub tags: BTreeMap<SafeInteger, &'a SourceXmlTag>,
}
impl<'a> Source<'a> {
    pub fn new(
        c: &'a CompoundDocument,
        p: &'a Package,
        e: &'a EditorialDocument,
        left: &mut u64,
    ) -> Result<Self> {
        spend(
            left,
            c.nodes.len().saturating_mul(40) + e.resolved.ordered_nodes.len().saturating_mul(88),
        )?;
        let mut children = vec![vec![]; c.nodes.len()];
        for (i, n) in c.nodes.iter().enumerate() {
            if let Some(parent) = n.parent {
                children[idx(parent)].push(safe(i));
            }
        }
        let mut occurrences: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (i, n) in e.resolved.ordered_nodes.iter().enumerate() {
            occurrences.entry(n.node).or_default().push(safe(i));
        }
        Ok(Self {
            native: Native {
                compound: c,
                package: p,
            },
            resolved: &e.resolved,
            children,
            occurrences,
            tags: e
                .resolved
                .xml_tags
                .iter()
                .map(|x| (x.source_node, x))
                .collect(),
        })
    }
    pub fn node(&self, placement: SafeInteger) -> SafeInteger {
        self.resolved.ordered_nodes[idx(placement)].node
    }
    pub fn parents(&self, placement: SafeInteger) -> impl Iterator<Item = SafeInteger> + '_ {
        std::iter::successors(Some(placement), |&p| {
            self.resolved.ordered_nodes[idx(p)].parent
        })
    }
    pub fn physical_parents(&self, node: SafeInteger) -> impl Iterator<Item = SafeInteger> + '_ {
        std::iter::successors(Some(node), |&n| self.native.parent(n))
    }
    pub fn anchor(&self, placement: SafeInteger, node: SafeInteger) -> Option<SafeInteger> {
        self.parents(placement).find(|&p| self.node(p) == node)
    }
    pub fn child(&self, node: SafeInteger, name: &str) -> Option<SafeInteger> {
        self.children[idx(node)]
            .iter()
            .copied()
            .find(|&i| self.native.name(i) == name)
    }
    pub fn xml_attr(&self, node: SafeInteger, key: &str) -> Option<&'a str> {
        self.tags.get(&node)?.attributes.iter().find_map(|&i| {
            (self.native.attr(i, "Name") == Some(key))
                .then(|| self.native.attr(i, "Value"))
                .flatten()
        })
    }
    pub fn text(&self, root: SafeInteger, left: &mut u64) -> Result<String> {
        let mut text = String::new();
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            if let Some(v) = self.native.data(i) {
                spend(left, v.len())?;
                text.push_str(v);
            }
            stack.extend(self.children[idx(i)].iter().rev());
        }
        Ok(text)
    }
    pub fn xml(&self, root: SafeInteger, left: &mut u64) -> Result<String> {
        use crate::hub::serialize::{Writer, declaration, qualified};
        let mut w = Writer::new(*left);
        let mut stack = vec![(root, false)];
        while let Some((i, closing)) = stack.pop() {
            let n = self.native.node(i);
            if let Some(name) = n.element_name() {
                let name = qualified(name);
                if closing {
                    w.close(&name)?;
                    continue;
                }
                w.open(&name)?;
                if i == root {
                    let mut ns = BTreeMap::new();
                    for j in self.physical_parents(i) {
                        for d in &self.native.node(j).namespace_declarations {
                            ns.entry(&d.prefix).or_insert(&d.uri);
                        }
                    }
                    for (k, v) in ns {
                        w.attr(&declaration(k), v)?;
                    }
                } else {
                    for d in &n.namespace_declarations {
                        w.attr(&declaration(&d.prefix), &d.uri)?;
                    }
                }
                for a in n.attributes() {
                    w.attr(&qualified(&a.name), &a.value)?;
                }
                w.raw(">")?;
                stack.push((i, true));
                stack.extend(self.children[idx(i)].iter().rev().map(|&j| (j, false)));
            } else {
                w.leaf(n)?;
            }
        }
        let bytes = w.finish();
        spend(left, bytes.len())?;
        Ok(String::from_utf8(bytes).expect("XML writer emits UTF-8"))
    }
}
