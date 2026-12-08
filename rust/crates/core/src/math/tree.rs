//! In-memory derived equation trees. All external XML enters through the core's bounded parser.
use super::*;
use crate::xml::XmlBudget;
use std::collections::BTreeMap;

pub(super) const MML: &str = "http://www.w3.org/1998/Math/MathML";
pub(super) type R<T> = Result<T, EngineError>;
pub(super) fn limit() -> EngineError {
    EngineError::new(
        "limit_exceeded",
        "math",
        "Equation projection exceeds its budget",
    )
}
pub(super) fn invalid(msg: &str) -> EngineError {
    EngineError::new("invalid_equation", "math", msg)
}

// Depth also bounds the Rust stack used by nested derived-tree transforms and Drop.
pub(super) const MAX_TREE_DEPTH: u64 = 96;
#[derive(Clone, Debug, Default)]
pub(super) struct Node {
    pub id: usize,
    pub name: String,
    pub attrs: BTreeMap<String, String>,
    pub kids: Vec<Node>,
    pub value: String,
}
pub(super) fn el(name: &str, kids: Vec<Node>) -> Node {
    Node {
        name: name.into(),
        kids,
        ..Default::default()
    }
}
pub(super) fn text(s: &str) -> Node {
    Node {
        name: "#text".into(),
        value: s.into(),
        ..Default::default()
    }
}
pub(super) fn token(name: &str, s: &str) -> Node {
    el(name, if s.is_empty() { vec![] } else { vec![text(s)] })
}
impl Node {
    pub fn attr(mut self, k: &str, v: &str) -> Self {
        self.attrs.insert(k.into(), v.into());
        self
    }
    pub fn get(&self, k: &str) -> &str {
        self.attrs.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn children<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a Node> {
        self.kids.iter().filter(move |c| c.name == k)
    }
    pub fn scalar(&self) -> &str {
        self.kids
            .first()
            .filter(|n| n.name == "#text")
            .map_or("", |n| &n.value)
    }
    pub fn field(&self, k: &str) -> &str {
        self.kids
            .iter()
            .find(|n| n.name == k)
            .map_or("", Node::scalar)
    }
    pub fn string_value(&self) -> String {
        let mut s = String::new();
        self.visit(&mut |n| {
            if n.name == "#text" {
                s.push_str(&n.value)
            }
        });
        s
    }
    pub fn visit<'a>(&'a self, f: &mut impl FnMut(&'a Node)) {
        f(self);
        for c in &self.kids {
            c.visit(f)
        }
    }
}

pub(super) fn parse(s: &str, limits: &Limits) -> R<Node> {
    if s.len() as u64 > limits.max_artifact_bytes.get() {
        return Err(limit());
    }
    let mut budget = XmlBudget {
        nodes_left: limits.max_xml_nodes.get(),
        text_left: limits.max_xml_text_bytes.get(),
    };
    let mut l = limits.clone();
    l.max_xml_depth = l.max_xml_depth.min(MAX_TREE_DEPTH.try_into().unwrap());
    let arena = XmlArena::parse(s.as_bytes(), &l, &mut budget)?;
    let mut nodes: Vec<Option<Node>> = arena
        .nodes
        .iter()
        .enumerate()
        .map(|(id, n)| {
            let mut out = match &n.kind {
                XmlNodeKind::Element { name, attributes } => {
                    let expanded = name.namespace.as_ref().map_or_else(
                        || name.local.clone(),
                        |ns| format!("{{{ns}}}{}", name.local),
                    );
                    let mut out = el(&expanded, vec![]);
                    for a in attributes {
                        let key = a
                            .name
                            .prefix
                            .as_ref()
                            .map(|p| format!("{p}:{}", a.name.local))
                            .unwrap_or_else(|| a.name.local.clone());
                        out.attrs.insert(key, a.value.clone());
                    }
                    out
                }
                XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => text(value),
                XmlNodeKind::Comment { value } => Node {
                    name: "#comment".into(),
                    value: value.clone(),
                    ..Default::default()
                },
                XmlNodeKind::ProcessingInstruction { target, data } => Node {
                    name: format!("?{target}"),
                    value: data.clone().unwrap_or_default(),
                    ..Default::default()
                },
            };
            out.id = id;
            Some(out)
        })
        .collect();
    for (i, n) in arena.nodes.iter().enumerate().rev() {
        let mut child = nodes[i].take().unwrap();
        child.kids.reverse();
        if let Some(p) = n.parent {
            nodes[p.get() as usize].as_mut().unwrap().kids.push(child)
        } else if !child.name.starts_with(['#', '?']) {
            return Ok(child);
        }
    }
    Err(invalid("Missing equation root"))
}

/// Bound all derived stages, including those for which no snapshot was requested.
pub(super) fn check(root: &Node, limits: &Limits) -> R<()> {
    let mut nodes = limits.max_xml_nodes.get();
    let mut bytes = limits.max_artifact_bytes.get();
    fn scan(n: &Node, depth: u64, nodes: &mut u64, bytes: &mut u64) -> R<()> {
        if depth == 0 {
            return Err(limit());
        }
        *nodes = nodes.checked_sub(1).ok_or_else(limit)?;
        let size = n.name.len()
            + n.value.len()
            + 16
            + n.attrs
                .iter()
                .map(|(k, v)| k.len() + v.len() + 8)
                .sum::<usize>();
        *bytes = bytes.checked_sub(size as u64).ok_or_else(limit)?;
        for c in &n.kids {
            scan(c, depth - 1, nodes, bytes)?
        }
        Ok(())
    }
    scan(
        root,
        limits.max_xml_depth.get().min(MAX_TREE_DEPTH),
        &mut nodes,
        &mut bytes,
    )
}
#[derive(Clone, Copy)]
pub(super) enum Namespace {
    Plain,
    Stage,
    Clean,
    Public,
}
pub(super) fn serialize(root: &Node, ns: Namespace, l: &Limits, available: u64) -> R<String> {
    let mut w = Writer {
        out: String::new(),
        nodes: l.max_xml_nodes.get(),
        text: l.max_xml_text_bytes.get(),
        bytes: available.min(l.max_artifact_bytes.get()),
        depth: l.max_xml_depth.get().min(MAX_TREE_DEPTH),
    };
    w.write(root, ns, 1)?;
    Ok(w.out)
}
struct Writer {
    out: String,
    nodes: u64,
    text: u64,
    bytes: u64,
    depth: u64,
}
impl Writer {
    fn put(&mut self, s: &str) -> R<()> {
        self.bytes = self.bytes.checked_sub(s.len() as u64).ok_or_else(limit)?;
        self.out.push_str(s);
        Ok(())
    }
    fn escape(&mut self, s: &str, attr: bool) -> R<()> {
        self.text = self.text.checked_sub(s.len() as u64).ok_or_else(limit)?;
        if s.chars().any(|c| {
            c < ' ' && !matches!(c, '\t' | '\r' | '\n') || matches!(c, '\u{fffe}' | '\u{ffff}')
        }) {
            return Err(invalid("Invalid XML character in equation value"));
        }
        let mut start = 0;
        for (i, c) in s.char_indices() {
            let replacement = match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' if attr => "&quot;",
                '\r' => "&#xD;",
                '\n' if attr => "&#xA;",
                '\t' if attr => "&#x9;",
                _ => continue,
            };
            self.put(&s[start..i])?;
            self.put(replacement)?;
            start = i + c.len_utf8();
        }
        self.put(&s[start..])
    }
    fn write(&mut self, n: &Node, ns: Namespace, depth: u64) -> R<()> {
        if depth > self.depth {
            return Err(limit());
        }
        self.nodes = self.nodes.checked_sub(1).ok_or_else(limit)?;
        if n.name == "#text" {
            return self.escape(&n.value, false);
        }
        if n.name == "#comment" {
            self.put("<!--")?;
            self.put(&n.value)?;
            return self.put("-->");
        }
        if n.name.starts_with('?') {
            self.put("<")?;
            self.put(&n.name)?;
            if !n.value.is_empty() {
                self.put(" ")?;
                self.put(&n.value)?;
            }
            return self.put("?>");
        }
        let prefix = if matches!(ns, Namespace::Public) {
            "mml:"
        } else {
            ""
        };
        self.put("<")?;
        self.put(prefix)?;
        self.put(&n.name)?;
        if depth == 1 && !matches!(ns, Namespace::Plain) {
            self.put(if prefix.is_empty() {
                " xmlns=\""
            } else {
                " xmlns:mml=\""
            })?;
            self.put(MML)?;
            self.put("\"")?;
            if matches!(ns, Namespace::Stage) {
                self.put(" xmlns:tr=\"http://transpect.io\"")?
            }
        }
        for (k, v) in &n.attrs {
            self.put(" ")?;
            self.put(k)?;
            self.put("=\"")?;
            self.escape(v, true)?;
            self.put("\"")?
        }
        if n.kids.is_empty() {
            return self.put("/>");
        }
        self.put(">")?;
        for c in &n.kids {
            self.write(c, ns, depth + 1)?
        }
        self.put("</")?;
        self.put(prefix)?;
        self.put(&n.name)?;
        self.put(">")
    }
}
