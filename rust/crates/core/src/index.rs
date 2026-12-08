use super::*;
use regex::Regex;
use std::sync::LazyLock;
struct Prefix {
    custom_also: Regex,
    ref_also: Regex,
    ref_see: Regex,
    strip: Regex,
    digits: Regex,
}
static PREFIX: LazyLock<Prefix> = LazyLock::new(|| Prefix {
    digits: Regex::new(r"^\d+$").unwrap(),
    custom_also: Regex::new(r"(?i)^\u{feff}?(siehe\p{Zs}auch|see\p{Zs}also|(s\.|siehe\p{Zs})a\.)")
        .unwrap(),
    ref_also: Regex::new(
        r"(?i)Topicn(siehe\p{Zs}auch|see\p{Zs}also|(s\.|siehe\p{Zs})a\.)[ \t\r\n]",
    )
    .unwrap(),
    ref_see: Regex::new(r"(?i)Topicn(siehe|see|s\.)[ \t\r\n]").unwrap(),
    strip: Regex::new(r"([Ss]iehe([ \t\r\n]auch)?|[Ss]ee([ \t\r\n]also)?|[Ss]\.(a\.)?)[ \t\r\n]")
        .unwrap(),
});
fn topic(t: &Tree, key: &str, b: &mut Budget) -> Result<ReferenceTarget> {
    b.work(key.len())?;
    let Some(ids) = t
        .ids
        .get(&("Topic", key.strip_suffix("Topicn").unwrap_or(key)))
    else {
        return Ok(missing("missing_topic"));
    };
    if ids.len() == 1 {
        return Ok(internal(ids[0]));
    }
    let mut preferred = None;
    for &i in ids {
        b.work(1)?;
        b.work(t.attr(i, "SortOrder").map_or(0, str::len))?;
        if t.attr(i, "SortOrder")
            .is_some_and(|s| !s.trim_matches([' ', '\t', '\n', '\r']).is_empty())
            && preferred.replace(i).is_some()
        {
            return Ok(missing("ambiguous_topic"));
        }
    }
    Ok(preferred.map_or(missing("ambiguous_topic"), internal))
}
fn record_page_markers(g: &mut Builder, b: &mut Budget) -> Result<()> {
    let t = g.tree;
    for i in 0..t.nodes.len() {
        let (source, end, number, hidden) = match t.name(i) {
            "HiddenText" => {
                let mut condition = None;
                for c in std::iter::once(i).chain(t.descendants(i, b)?) {
                    let attrs = t.nodes[c].xml.attributes();
                    b.work(attrs.len())?;
                    for a in attrs
                        .iter()
                        .filter(|a| a.name.local == "AppliedConditions")
                        .map(|a| &a.value)
                    {
                        b.work(a.len())?;
                        if a.contains("Condition/PageEnd") {
                            condition = Some((c, true));
                        } else if a.contains("Condition/PageStart") && condition.is_none() {
                            condition = Some((c, false));
                        }
                    }
                }
                let Some((c, end)) = condition else { continue };
                let mut value = String::new();
                for c in t.descendants(i, b)? {
                    if t.nodes[c].parent.is_some_and(|p| t.name(p) == "Content")
                        && let XmlNodeKind::Text { value: s } | XmlNodeKind::Cdata { value: s } =
                            &t.nodes[c].xml.kind
                    {
                        b.bytes(s.len())?;
                        value.push_str(s);
                    }
                }
                b.bytes(value.len())?;
                let mut normalized = String::new();
                for token in value
                    .split([' ', '\r', '\n', '\t'])
                    .filter(|s| !s.is_empty())
                {
                    if !normalized.is_empty() {
                        normalized.push(' ');
                    }
                    normalized.push_str(token);
                }
                let number = normalized
                    .rsplit_once('_')
                    .map(|(_, x)| x)
                    .filter(|x| PREFIX.digits.is_match(x))
                    .unwrap_or(&normalized);
                (c, end, b.string(number)?, Some(normalized))
            }
            "HyperlinkURLDestination" | "Hyperlink" => {
                let source = if t.name(i) == "Hyperlink" {
                    b.work(t.nodes[i].children.len())?;
                    let Some(p) = t.child(i, "Properties") else {
                        continue;
                    };
                    b.work(t.nodes[p].children.len())?;
                    let Some(d) = t.child(p, "Destination") else {
                        continue;
                    };
                    let key = text(t, d, b)?;
                    let Some(u) = t.unique("HyperlinkURLDestination", Some(&key)) else {
                        continue;
                    };
                    u
                } else {
                    i
                };
                let url = t.attr(source, "DestinationURL").unwrap_or("");
                let Some((end, num)) = url
                    .strip_prefix("endpage_")
                    .map(|n| (true, n))
                    .or_else(|| url.strip_prefix("page_").map(|n| (false, n)))
                else {
                    continue;
                };
                (source, end, b.string(num)?, None)
            }
            _ => continue,
        };
        b.records(1)?;
        g.node(i, b)?;
        g.node(source, b)?;
        g.graph.page_markers.push(IndexPageMarker {
            owner: safe(i),
            source: safe(source),
            end,
            number,
            hidden_text: hidden,
        });
    }
    Ok(())
}
pub(super) fn build(g: &mut Builder, b: &mut Budget) -> Result<()> {
    record_page_markers(g, b)?;
    let t = g.tree;
    let mut see = BTreeMap::<usize, Vec<usize>>::new();
    for i in 0..t.nodes.len() {
        match t.name(i) {
            "Topic" => {
                b.records(1)?;
                g.node(i, b)?;
                let p = t.nodes[i]
                    .parent
                    .filter(|&p| t.name(p) == "Topic")
                    .map(safe);
                g.graph.topics.push(IndexTopic {
                    node: safe(i),
                    parent: p,
                    name: b.string(t.attr(i, "Name").unwrap_or(""))?,
                    sort_as: t
                        .attr(i, "SortOrder")
                        .filter(|s| !s.trim_matches([' ', '\t', '\n', '\r']).is_empty())
                        .map(|s| b.string(s))
                        .transpose()?,
                });
            }
            "CrossReference" if t.nodes[i].parent.is_some_and(|p| t.name(p) == "Topic") => {
                let parent = t.nodes[i].parent.unwrap();
                let key = t.attr(i, "ReferencedTopic").unwrap_or("");
                let mut also = t
                    .attr(i, "CrossReferenceType")
                    .unwrap_or("")
                    .contains("Also");
                let mut stripped = std::borrow::Cow::Borrowed(key);
                if t.attr(i, "CrossReferenceType") == Some("CustomCrossReferenceBefore") {
                    let custom = t.attr(i, "CustomTypeString").unwrap_or("");
                    b.work(key.len().saturating_add(custom.len()).saturating_mul(4))?;
                    also = PREFIX.custom_also.is_match(custom) || PREFIX.ref_also.is_match(key);
                    if PREFIX.ref_see.is_match(key) {
                        b.bytes(key.len())?;
                        stripped = PREFIX.strip.replace_all(key, "");
                    }
                    // Unrecognized custom types are see-like in the subsequent index pass.
                }
                let target = topic(t, &stripped, b)?;
                if also {
                    let key = stripped.strip_suffix("Topicn").unwrap_or(&stripped);
                    b.bytes(key.len())?;
                    b.records(1)?;
                    g.graph.index_labels.insert(
                        safe(i),
                        key.split_once("Topicn")
                            .map_or("", |(_, s)| s)
                            .replace("Topicn", ", "),
                    );
                }
                if !also && let ReferenceTarget::Internal { node } = target {
                    b.indexes(2)?;
                    see.entry(parent).or_default().push(node.get() as usize);
                }
                g.edge(
                    i,
                    Some(parent),
                    if also {
                        ReferenceUse::SeeAlso
                    } else {
                        ReferenceUse::See
                    },
                    target,
                    None,
                    b,
                )?;
            }
            "PageReference" => {
                let target = topic(t, t.attr(i, "ReferencedTopic").unwrap_or(""), b)?;
                g.edge(i, None, ReferenceUse::IndexPlacement, target, None, b)?;
            }
            _ => (),
        }
    }
    // A see-only cycle cannot lead to a terminal topic. Never recursively expand it.
    // Reciprocal see-also navigation, and an endnote's call/backlink, are legitimate.
    // Zero marks an active topic. A positive value records its DFS finish order.
    let mut state = BTreeMap::<usize, usize>::new();
    let mut finished = 0;
    let mut has_cycle = false;
    for (&root, children) in &see {
        if children
            .first()
            .is_some_and(|first| children.iter().any(|other| other != first))
        {
            t.warning(
                root,
                "multiple_see",
                "Topic has multiple see references",
                b,
                &mut g.graph.diagnostics,
            )?;
        }
        if t.child(root, "Topic").is_some() {
            t.warning(
                root,
                "see_with_subtopics",
                "Topic has both a see reference and child topics",
                b,
                &mut g.graph.diagnostics,
            )?;
        }
        if state.contains_key(&root) {
            continue;
        }
        b.indexes(1)?;
        let mut stack = vec![(root, false)];
        while let Some((i, exit)) = stack.pop() {
            b.work(1)?;
            if exit {
                finished += 1;
                state.insert(i, finished);
                continue;
            }
            match state.get(&i) {
                Some(0) => {
                    has_cycle = true;
                    t.warning(
                        i,
                        "index_reference_cycle",
                        "Cyclic see references",
                        b,
                        &mut g.graph.diagnostics,
                    )?;
                    continue;
                }
                Some(_) => continue,
                None => (),
            }
            b.indexes(2)?;
            state.insert(i, 0);
            stack.push((i, true));
            if let Some(children) = see.get(&i) {
                b.indexes(children.len())?;
                stack.extend(children.iter().rev().map(|&c| (c, false)));
            }
        }
    }
    if has_cycle {
        mark_cyclic_see_edges(&mut g.graph, see, state, b)?;
    }
    Ok(())
}

/// The second pass of Kosaraju's algorithm reuses the native DFS finish order.
/// Each internal See edge in a strongly connected component participates in a
/// cycle, including edges other than the one which triggered the diagnostic.
fn mark_cyclic_see_edges(
    graph: &mut ReferenceGraph,
    see: BTreeMap<usize, Vec<usize>>,
    mut components: BTreeMap<usize, usize>,
    b: &mut Budget,
) -> Result<()> {
    b.indexes(components.len().saturating_mul(2))?;
    let mut order = vec![0; components.len()];
    for (&topic, finish) in &mut components {
        order[*finish - 1] = topic;
        *finish = usize::MAX;
    }
    let mut incoming = BTreeMap::<usize, Vec<usize>>::new();
    for (topic, links) in see {
        b.indexes(links.len().saturating_mul(2))?;
        for destination in links {
            incoming.entry(destination).or_default().push(topic);
        }
    }
    let mut stack = Vec::new();
    for root in order.into_iter().rev() {
        if components[&root] != usize::MAX {
            continue;
        }
        components.insert(root, root);
        stack.push(root);
        while let Some(topic) = stack.pop() {
            if let Some(links) = incoming.get(&topic) {
                b.work(links.len())?;
                for predecessor in links {
                    let component = components.get_mut(predecessor).expect("visited See topic");
                    if *component == usize::MAX {
                        *component = root;
                        stack.push(*predecessor);
                    }
                }
            }
        }
    }
    b.work(graph.edges.len())?;
    for edge in &graph.edges {
        if edge.usage == ReferenceUse::See
            && let (Some(owner), ReferenceTarget::Internal { node }) = (edge.owner, &edge.target)
            && components[&(owner.get() as usize)] == components[&(node.get() as usize)]
        {
            b.indexes(1)?;
            graph.cyclic_see_links.push((edge.source, *node));
        }
    }
    Ok(())
}
