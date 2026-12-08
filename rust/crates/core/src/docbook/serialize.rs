//! A derived mixed-content tree. The immutable Hub XML has already passed the
//! generated-XML budgets. Reuse the core parser to retain expanded names and bindings.
use crate::{
    hub::serialize::{DB, Writer, declaration, qualified},
    xml::XmlBudget,
    *,
};

use std::collections::BTreeMap;

pub(super) type R<T> = Result<T, EngineError>;

pub(crate) struct Node {
    pub id: usize,
    pub kind: XmlNodeKind,
    pub namespaces: Vec<NamespaceDeclaration>,
    pub children: Vec<Node>,
}
impl Node {
    pub fn name(&self) -> Option<&ExpandedName> {
        if let XmlNodeKind::Element { name, .. } = &self.kind {
            Some(name)
        } else {
            None
        }
    }
    pub fn is(&self, local: &str) -> bool {
        self.name()
            .is_some_and(|q| q.namespace.as_deref() == Some(DB) && q.local == local)
    }
    pub fn attrs(&self) -> &[XmlAttribute] {
        if let XmlNodeKind::Element { attributes, .. } = &self.kind {
            attributes
        } else {
            &[]
        }
    }
    pub fn get(&self, ns: Option<&str>, k: &str) -> Option<&str> {
        self.attrs()
            .iter()
            .find(|a| a.name.namespace.as_deref() == ns && a.name.local == k)
            .map(|a| a.value.as_str())
    }
    pub fn set(&mut self, k: &str, v: String) {
        let XmlNodeKind::Element { attributes, .. } = &mut self.kind else {
            return;
        };
        if let Some(a) = attributes
            .iter_mut()
            .find(|a| a.name.namespace.is_none() && a.name.local == k)
        {
            a.value = v;
        } else {
            attributes.push(XmlAttribute {
                name: ExpandedName {
                    local: k.into(),
                    namespace: None,
                    prefix: None,
                },
                value: v,
            })
        }
    }
    pub fn rename(&mut self, k: &str) {
        if let XmlNodeKind::Element { name, .. } = &mut self.kind {
            name.local = k.into();
        }
    }
    pub fn element(k: &str) -> Self {
        Self::leaf(XmlNodeKind::Element {
            name: ExpandedName {
                local: k.into(),
                namespace: Some(DB.into()),
                prefix: None,
            },
            attributes: vec![],
        })
    }
    pub fn leaf(kind: XmlNodeKind) -> Self {
        Self {
            id: usize::MAX,
            kind,
            namespaces: vec![],
            children: vec![],
        }
    }
    pub fn text(v: String) -> Self {
        Self::leaf(XmlNodeKind::Text { value: v })
    }
    pub fn value(&self) -> Option<&str> {
        match &self.kind {
            XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => Some(value),
            _ => None,
        }
    }
    pub fn visit(&self, f: &mut impl FnMut(&Node) -> R<()>) -> R<()> {
        f(self)?;
        for c in &self.children {
            c.visit(f)?
        }
        Ok(())
    }
    pub fn edit(&mut self, f: &mut impl FnMut(&mut Node) -> R<()>) -> R<()> {
        for c in &mut self.children {
            c.edit(f)?
        }
        f(self)
    }
}

pub(crate) fn parse(h: &HubDocument, bytes: &[u8]) -> R<Node> {
    let mut limits = h.limits.clone();
    // Recursive derived-tree transformations and drop also run on the WASM stack.
    limits.max_xml_depth = limits.max_xml_depth.min(192.try_into().unwrap());
    let arena = XmlArena::parse(
        bytes,
        &limits,
        &mut XmlBudget {
            nodes_left: limits.max_xml_nodes.get(),
            text_left: limits.max_xml_text_bytes.get(),
        },
    )?;
    let mut nodes: Vec<_> = arena
        .nodes
        .into_iter()
        .enumerate()
        .map(|(id, node)| {
            (
                node.parent,
                Some(Node {
                    id,
                    kind: node.kind,
                    namespaces: node.namespace_declarations,
                    children: vec![],
                }),
            )
        })
        .collect();
    let mut doc = Node::element("#document");
    for i in (0..nodes.len()).rev() {
        let (parent, slot) = &mut nodes[i];
        let mut n = slot.take().unwrap();
        n.children.reverse();
        match *parent {
            Some(p) => nodes[p.get() as usize].1.as_mut().unwrap().children.push(n),
            None => doc.children.push(n),
        }
    }
    doc.children.reverse();
    Ok(doc)
}

/// Capture only selected in-scope environments before moving note blocks. A
/// lexical QName in a foreign annotation can depend on any ancestor binding.
pub(super) fn selected_scopes(
    doc: &Node,
    sites: &std::collections::BTreeSet<usize>,
    budget: &mut u64,
) -> R<std::collections::BTreeMap<usize, std::collections::BTreeMap<String, String>>> {
    use std::collections::{BTreeMap, BTreeSet};
    type Scope = BTreeMap<String, String>;
    fn walk<'a>(
        n: &'a Node,
        sites: &BTreeSet<usize>,
        bindings: &mut BTreeMap<&'a str, &'a str>,
        out: &mut BTreeMap<usize, Scope>,
        budget: &mut u64,
    ) -> R<()> {
        let mut changes = vec![];
        for d in &n.namespaces {
            crate::xml::charge(budget, 96, "DocBook note namespace index")?;
            let previous = bindings.insert(&d.prefix, &d.uri);
            changes.push((d.prefix.as_str(), previous));
        }
        if sites.contains(&n.id) {
            let mut scope = Scope::new();
            for (&k, &v) in bindings.iter() {
                crate::xml::charge(
                    budget,
                    96 + k.len() as u64 + v.len() as u64,
                    "Relocated note namespace bindings",
                )?;
                scope.insert(k.into(), v.into());
            }
            out.insert(n.id, scope);
        }
        for c in &n.children {
            walk(c, sites, bindings, out, budget)?
        }
        for (k, v) in changes {
            if let Some(uri) = v {
                bindings.insert(k, uri);
            } else {
                bindings.remove(k);
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    if !sites.is_empty() {
        walk(doc, sites, &mut BTreeMap::new(), &mut out, budget)?;
    }
    Ok(out)
}

/// Measure the surviving tree, including attributes and expanded namespace names,
/// before generating nodes or growing text. Freed Hub metadata does not consume
/// the derived article's quota.
pub(super) fn remaining(doc: &Node, limits: &Limits) -> R<XmlBudget> {
    let mut budget = XmlBudget {
        nodes_left: limits.max_xml_nodes.get(),
        text_left: limits.max_xml_text_bytes.get(),
    };
    for child in &doc.children {
        child.visit(&mut |n| {
            let nodes = 1 + n.namespaces.len() + n.attrs().len();
            let mut bytes = n
                .namespaces
                .iter()
                .map(|d| Writer::attribute_value_len(&d.uri))
                .sum::<u64>();
            match &n.kind {
                XmlNodeKind::Element { name, attributes } => {
                    bytes += name
                        .namespace
                        .as_deref()
                        .map_or(0, Writer::attribute_value_len);
                    for a in attributes {
                        bytes += a.value.len() as u64
                            + a.name
                                .namespace
                                .as_deref()
                                .map_or(0, Writer::attribute_value_len);
                    }
                }
                XmlNodeKind::Comment { value }
                | XmlNodeKind::Text { value }
                | XmlNodeKind::Cdata { value } => bytes += value.len() as u64,
                XmlNodeKind::ProcessingInstruction { data, .. } => {
                    bytes += data.as_ref().map_or(0, String::len) as u64
                }
            }
            crate::xml::charge(
                &mut budget.nodes_left,
                nodes as u64,
                "DocBook generated nodes",
            )?;
            crate::xml::charge(&mut budget.text_left, bytes, "DocBook generated text")
        })?;
    }
    Ok(budget)
}

/// Local declarations which actually change a phrase's inherited environment.
/// Siblings have the same parent, so equal deltas imply equal effective bindings.
pub(super) fn phrase_bindings(doc: &Node, budget: &mut u64) -> R<BTreeMap<usize, Vec<usize>>> {
    fn walk<'a>(
        node: &'a Node,
        scope: &mut BTreeMap<&'a str, &'a str>,
        out: &mut BTreeMap<usize, Vec<usize>>,
        budget: &mut u64,
    ) -> R<()> {
        let mut restore = vec![];
        for (i, d) in node.namespaces.iter().enumerate() {
            if scope.get(d.prefix.as_str()).copied().unwrap_or("") == d.uri {
                continue;
            }
            crate::xml::charge(budget, 112, "DocBook namespace scopes")?;
            restore.push((d.prefix.as_str(), scope.insert(&d.prefix, &d.uri)));
            if node.is("phrase") {
                crate::xml::charge(budget, 80, "DocBook phrase bindings")?;
                out.entry(node.id).or_default().push(i);
            }
        }
        for c in &node.children {
            walk(c, scope, out, budget)?
        }
        for (k, prior) in restore.into_iter().rev() {
            if let Some(v) = prior {
                scope.insert(k, v);
            } else {
                scope.remove(k);
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk(doc, &mut BTreeMap::new(), &mut out, budget)?;
    Ok(out)
}

// The writer and its reservation must agree on the exact default inherited by
// every child, including foreign defaults and explicit resets.
fn default_binding<'a>(n: &'a Node, name: &'a ExpandedName, parent: &'a str) -> (&'a str, bool) {
    let declared = n
        .namespaces
        .iter()
        .find(|d| d.prefix.is_empty())
        .map_or(parent, |d| d.uri.as_str());
    let namespace = name.namespace.as_deref().unwrap_or("");
    if name.prefix.is_none() && declared != namespace {
        (namespace, true)
    } else {
        (declared, false)
    }
}

pub(super) fn emit(doc: &Node, limit: u64, mut budget: XmlBudget) -> R<Vec<u8>> {
    fn reserve(n: &Node, parent: &str, budget: &mut XmlBudget) -> R<()> {
        let Some(name) = n.name() else { return Ok(()) };
        let (default, implicit) = default_binding(n, name, parent);
        if implicit {
            crate::xml::charge(
                &mut budget.nodes_left,
                1,
                "DocBook implicit namespace nodes",
            )?;
            crate::xml::charge(
                &mut budget.text_left,
                Writer::attribute_value_len(default),
                "DocBook implicit namespace URI bytes",
            )?;
        }
        for child in &n.children {
            reserve(child, default, budget)?;
        }
        Ok(())
    }
    // The declaration's following newline is one serialized whitespace node.
    crate::xml::charge(&mut budget.nodes_left, 1, "DocBook generated nodes")?;
    crate::xml::charge(&mut budget.text_left, 1, "DocBook generated text")?;
    for child in &doc.children {
        reserve(child, "", &mut budget)?
    }

    fn write(w: &mut Writer, n: &Node, parent_default: &str) -> R<()> {
        match &n.kind {
            XmlNodeKind::Element { name, attributes } => {
                let q = qualified(name);
                w.open(&q)?;
                let (default, implicit) = default_binding(n, name, parent_default);
                for d in &n.namespaces {
                    w.attr(&declaration(&d.prefix), &d.uri)?;
                }
                if implicit {
                    w.attr("xmlns", default)?;
                }
                for a in attributes {
                    w.attr(&qualified(&a.name), &a.value)?
                }
                if n.children.is_empty() {
                    return w.raw("/>");
                }
                w.raw(">")?;
                for c in &n.children {
                    write(w, c, default)?;
                }
                w.close(&q)
            }
            XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => w.text(value),
            XmlNodeKind::Comment { value } => {
                w.raw("<!--")?;
                w.raw(value)?;
                w.raw("-->")
            }
            XmlNodeKind::ProcessingInstruction { target, data } => {
                w.raw("<?")?;
                w.raw(target)?;
                if let Some(s) = data {
                    w.raw(" ")?;
                    w.raw(s)?
                }
                w.raw("?>")
            }
        }
    }
    let mut w = Writer::new(limit);
    w.raw("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n")?;
    for c in &doc.children {
        write(&mut w, c, "")?;
    }
    Ok(w.finish())
}

/// Keep declarations supporting names or lexical QNames (also inside foreign
/// annotations). Drop unused Hub vocabulary prefixes. Never elide a default
/// namespace reset on an element with a different expanded name.
pub(super) fn prune_bindings(doc: &mut Node) -> R<()> {
    use std::collections::BTreeSet;
    let mut used = BTreeSet::new();
    fn value_prefixes(s: &str, set: &mut BTreeSet<String>) {
        for (i, _) in s.match_indices(':') {
            let prefix = s[..i]
                .rsplit(|c: char| !::xml::common::is_name_char(c) || c == ':')
                .next()
                .unwrap_or("");
            if !prefix.is_empty() {
                set.insert(prefix.into());
            }
        }
    }
    doc.visit(&mut |n| {
        if let Some(prefix) = n.name().and_then(|q| q.prefix.as_ref()) {
            used.insert(prefix.clone());
        }
        for a in n.attrs() {
            if let Some(p) = &a.name.prefix {
                used.insert(p.clone());
            }
            value_prefixes(&a.value, &mut used);
        }
        if let Some(s) = n.value() {
            value_prefixes(s, &mut used);
        }
        Ok(())
    })?;
    doc.edit(&mut |n| {
        n.namespaces.retain(|d| {
            d.prefix.is_empty()
                || used.contains(&d.prefix)
                || !matches!(
                    d.uri.as_str(),
                    DB | "http://transpect.io/hub"
                        | super::IDML
                        | super::CSS
                        | "http://www.w3.org/1999/xlink"
                )
        });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserves_the_actual_escaped_namespace_uri_before_writing() {
        let mut child = Node::element("value");
        if let XmlNodeKind::Element { name, .. } = &mut child.kind {
            name.namespace = Some("urn:a&b".into());
        }
        let mut doc = Node::text(String::new());
        doc.children.push(child);
        let escaped = "urn:a&amp;b";
        let bytes = emit(
            &doc,
            1000,
            XmlBudget {
                nodes_left: 2,
                text_left: 1 + escaped.len() as u64,
            },
        )
        .unwrap();
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .contains("xmlns=\"urn:a&amp;b\"")
        );
        let error = emit(
            &doc,
            1000,
            XmlBudget {
                nodes_left: 2,
                text_left: escaped.len() as u64,
            },
        )
        .unwrap_err();
        assert_eq!(
            error.diagnostic().unwrap().message,
            "DocBook implicit namespace URI bytes"
        );
    }

    #[test]
    fn writes_generated_docbook_children_under_a_foreign_default() {
        let mut outer = Node::element("article");
        if let XmlNodeKind::Element { name, .. } = &mut outer.kind {
            name.prefix = Some("db".into());
        }
        for (prefix, uri) in [("db", DB), ("", "urn:foreign")] {
            outer.namespaces.push(NamespaceDeclaration {
                prefix: prefix.into(),
                uri: uri.into(),
            });
        }
        outer.children.push(Node::element("anchor"));
        let mut doc = Node::text(String::new());
        doc.children.push(outer);
        // Exact spare capacity after explicit tree accounting: the prologue
        // newline, then the generated anchor's extra binding and its URI.
        let bytes = emit(
            &doc,
            1000,
            XmlBudget {
                nodes_left: 2,
                text_left: 1 + DB.len() as u64,
            },
        )
        .unwrap();
        let err = emit(
            &doc,
            1000,
            XmlBudget {
                nodes_left: 2,
                text_left: DB.len() as u64,
            },
        )
        .unwrap_err();
        assert_eq!(
            err.diagnostic().unwrap().message,
            "DocBook implicit namespace URI bytes"
        );
        let err = emit(
            &doc,
            1000,
            XmlBudget {
                nodes_left: 1,
                text_left: 1000,
            },
        )
        .unwrap_err();
        assert_eq!(
            err.diagnostic().unwrap().message,
            "DocBook implicit namespace nodes"
        );
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .contains("<anchor xmlns=\"http://docbook.org/ns/docbook\"/>")
        );
    }
}
