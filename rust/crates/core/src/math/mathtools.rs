use super::*;
use crate::xml::XmlBudget;
use std::collections::BTreeMap;
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-16\" standalone=\"yes\"?>";
pub(crate) fn remove_declaration(value: &str) -> String {
    value
        .replace(&format!("{DECL}\u{2028}"), "")
        .replace(DECL, "")
}
pub(super) fn convert(xml: &str, l: &Limits, source: &SourceRef) -> EngineResult<MathMlResult> {
    if xml.len() as u64 > l.max_part_bytes.get().min(l.max_artifact_bytes.get()) {
        return Err(tree::limit());
    }
    let xml = remove_declaration(xml);
    let mut budget = XmlBudget {
        nodes_left: l.max_xml_nodes.get(),
        text_left: l.max_xml_text_bytes.get(),
    };
    let mut l = l.clone();
    l.max_xml_depth = l
        .max_xml_depth
        .min(tree::MAX_TREE_DEPTH.try_into().unwrap());
    // p:unescape-markup parses the contents of MathToolsML as an XML fragment.
    let envelope = format!("<wrapper>{xml}</wrapper>");
    let arena = XmlArena::parse(envelope.as_bytes(), &l, &mut budget)?;
    let root = arena
        .nodes
        .iter()
        .position(|n| n.parent.is_none() && n.element_name().is_some())
        .ok_or_else(|| tree::invalid("Empty MathTools markup"))?;
    let mut children = vec![vec![]; arena.nodes.len()];
    for (i, n) in arena.nodes.iter().enumerate() {
        if let Some(p) = n.parent {
            children[p.get() as usize].push(i);
        }
    }
    let roots = children[root]
        .iter()
        .copied()
        .filter(|&i| {
            arena.nodes[i]
                .element_name()
                .is_some_and(|q| q.namespace.as_deref() == Some(tree::MML) && q.local == "math")
        })
        .collect::<Vec<_>>();
    native(
        &arena.nodes.iter().collect::<Vec<_>>(),
        &children,
        &roots,
        &BTreeMap::new(),
        &l,
        source,
    )
}
pub(crate) fn native(
    nodes: &[&XmlNode],
    children: &[Vec<usize>],
    roots: &[usize],
    inherited: &BTreeMap<String, String>,
    limits: &Limits,
    source: &SourceRef,
) -> EngineResult<MathMlResult> {
    if roots.is_empty() {
        return Err(tree::invalid("Expected a MathML math element"));
    }
    let mut left = limits.max_artifact_bytes.get();
    let mut xml = tree::el("mml:math", vec![]).attr("xmlns:mml", tree::MML);
    for &root in roots {
        xml.kids.append(&mut copy_children(
            nodes, children, root, inherited, limits, &mut left,
        )?);
    }
    let mathml = tree::serialize(
        &xml,
        Namespace::Plain,
        limits,
        limits.max_artifact_bytes.get(),
    )?;
    Ok(OperationOutput::new(MathMlResult {
        mathml,
        source: source.clone(),
        display: MathDisplay::Inline,
        snapshots: vec![],
    }))
}
fn copy_children(
    nodes: &[&XmlNode],
    children: &[Vec<usize>],
    root: usize,
    inherited: &BTreeMap<String, String>,
    limits: &Limits,
    left: &mut u64,
) -> R<Vec<Node>> {
    let mut charge = |cost: usize| -> R<()> {
        *left = left.checked_sub(cost as u64).ok_or_else(tree::limit)?;
        Ok(())
    };
    let qualified = |name: &crate::ExpandedName| {
        name.prefix
            .as_ref()
            .map_or_else(|| name.local.clone(), |p| format!("{p}:{}", name.local))
    };
    let binding = |prefix: &str| {
        if prefix.is_empty() {
            "xmlns".into()
        } else {
            format!("xmlns:{prefix}")
        }
    };
    let xml = Node::default();
    // Retain inherited bindings required by foreign annotations and QName-valued attributes.
    let mut ancestors: BTreeMap<&str, &str> = inherited
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    for ns in &nodes[root].namespace_declarations {
        ancestors.insert(&ns.prefix, &ns.uri);
    }
    let cap = limits.max_xml_depth.get().min(tree::MAX_TREE_DEPTH);
    let mut stack: Vec<(usize, usize, Node)> = vec![(root, 0, xml)];
    let xml = loop {
        let (id, next, _) = stack.last_mut().expect("root is on stack");
        let Some(&i) = children[*id].get(*next) else {
            let finished = stack.pop().unwrap().2;
            if let Some(parent) = stack.last_mut() {
                parent.2.kids.push(finished);
                continue;
            }
            break finished;
        };
        *next += 1;
        if stack.len() as u64 >= cap {
            return Err(tree::limit());
        }
        let n = nodes[i];
        charge(32)?;
        let mut c = match &n.kind {
            XmlNodeKind::Element { name, attributes } => {
                let mut c = tree::el(&qualified(name), vec![]);
                if stack.len() == 1 {
                    for (&k, &v) in &ancestors {
                        if k == "mml" && v == tree::MML {
                            continue;
                        }
                        charge(k.len() + v.len() + 16)?;
                        c = c.attr(&binding(k), v);
                    }
                }
                for ns in &n.namespace_declarations {
                    charge(ns.prefix.len() + ns.uri.len() + 16)?;
                    c = c.attr(&binding(&ns.prefix), &ns.uri);
                }
                for a in attributes {
                    charge(
                        a.name.local.len()
                            + a.name.prefix.as_ref().map_or(0, String::len)
                            + a.value.len()
                            + 16,
                    )?;
                    c = c.attr(&qualified(&a.name), &a.value);
                }
                c
            }
            XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => {
                charge(value.len())?;
                tree::text(value)
            }
            XmlNodeKind::Comment { value } => {
                charge(value.len())?;
                Node {
                    name: "#comment".into(),
                    value: value.clone(),
                    ..Default::default()
                }
            }
            XmlNodeKind::ProcessingInstruction { target, data } => {
                charge(target.len() + data.as_ref().map_or(0, String::len))?;
                Node {
                    name: format!("?{target}"),
                    value: data.clone().unwrap_or_default(),
                    ..Default::default()
                }
            }
        };

        c.id = i;
        stack.push((i, 0, c));
    };
    Ok(xml.kids)
}
