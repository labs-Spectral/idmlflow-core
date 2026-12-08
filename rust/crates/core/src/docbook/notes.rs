//! D012/D013 note relocation uses the emitted native range, not the next para
//! in reading order. A second call references the same relocated body.
use super::{
    serialize::{Node, R},
    text,
};
use crate::{hub::serialize::XML, *};
use std::collections::{BTreeMap, BTreeSet};
fn issue(g: &ReferenceGraph, source: Option<SafeInteger>, code: &str, msg: &str) -> Diagnostic {
    let loc = source.and_then(|s| g.nodes.get(&s)).map(|n| &n.source);
    Diagnostic {
        phase: "docbook".into(),
        severity: Severity::Warning,
        code: code.into(),
        message: msg.into(),
        part: loc.map(|l| l.part.clone()),
        locator: loc.map(|l| l.locator),
    }
}
fn set_id(n: &mut Node, id: &str) {
    if let XmlNodeKind::Element { attributes, .. } = &mut n.kind {
        attributes.push(XmlAttribute {
            name: ExpandedName {
                prefix: Some("xml".into()),
                namespace: Some(XML.into()),
                local: "id".into(),
            },
            value: id.into(),
        });
    }
}
pub(crate) struct Prepared<'a> {
    pub bytes: std::borrow::Cow<'a, [u8]>,
    starts: Vec<(usize, SafeInteger)>,
    budget: u64,
}
/// Only a called single-block body without an enclosing para needs a derived
/// receiver. Wrap the exact emitted span before parsing so adjacent authored
/// text cannot coalesce across the ownership boundary.
pub(crate) fn prepare(h: &HubDocument) -> R<Prepared<'_>> {
    use std::borrow::Cow;
    let mut budget = h.limits.max_artifact_bytes.get();
    let count = h
        .endnote_paragraphs
        .len()
        .saturating_add(h.bare_endnotes.len());
    crate::xml::charge(
        &mut budget,
        count.saturating_mul(48) as u64,
        "DocBook note ownership",
    )?;
    if h.bare_endnotes.is_empty() {
        return Ok(Prepared {
            bytes: Cow::Borrowed(&h.xml),
            starts: h.endnote_paragraphs.clone(),
            budget,
        });
    }
    let mut starts = h.endnote_paragraphs.clone();
    let targets: BTreeSet<_> = h
        .draft
        .references
        .elements
        .iter()
        .filter(|r| r.remap == Some("EndnoteRange"))
        .filter_map(|r| r.linkend.as_deref())
        .collect();
    let called: BTreeSet<_> = h
        .draft
        .references
        .elements
        .iter()
        .filter(|r| {
            r.role == Some("hub:endnote") && r.id.as_deref().is_some_and(|s| targets.contains(s))
        })
        .map(|r| r.placement)
        .collect();
    let mut spans = h
        .bare_endnotes
        .iter()
        .filter(|s| called.contains(&s.2))
        .peekable();
    if spans.peek().is_none() {
        return Ok(Prepared {
            bytes: Cow::Borrowed(&h.xml),
            starts,
            budget,
        });
    }
    let mut output = Vec::new();
    let mut at = 0;
    let mut existing = starts.iter().peekable();
    let mut positions = vec![];
    for &(a, b, owner) in spans {
        if a < at || b < a || b > h.xml.len() {
            return Err(EngineError::new(
                "invalid_hub",
                "docbook",
                "Overlapping native note spans",
            ));
        }
        let shift = output.len() - at;
        while existing.peek().is_some_and(|s| s.0 < a) {
            let (p, owner) = *existing.next().unwrap();
            positions.push((p + shift, owner));
        }
        if h.xml.len().saturating_add(shift).saturating_add(13) as u64
            > h.limits.max_artifact_bytes.get()
        {
            return Err(EngineError::limit("Derived endnote receivers"));
        }
        output.extend_from_slice(&h.xml[at..a]);
        positions.push((output.len(), owner));
        output.extend_from_slice(b"<para>");
        output.extend_from_slice(&h.xml[a..b]);
        output.extend_from_slice(b"</para>");
        at = b;
    }
    positions.extend(existing.map(|(p, o)| (p + output.len() - at, *o)));
    output.extend_from_slice(&h.xml[at..]);
    starts = positions;
    Ok(Prepared {
        bytes: Cow::Owned(output),
        starts,
        budget,
    })
}
fn owned_paragraphs(input: &Prepared, doc: &Node) -> R<BTreeMap<SafeInteger, Vec<usize>>> {
    use quick_xml::events::Event;
    if input.starts.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut ids = vec![];
    let mut budget = input.budget;
    for c in &doc.children {
        c.visit(&mut |n| {
            if n.name().is_some() {
                crate::xml::charge(&mut budget, 16, "DocBook element ownership stream")?;
                ids.push((n.id, n.is("para")));
            }
            Ok(())
        })?
    }
    let mut ids = ids.into_iter();
    let mut result = BTreeMap::<_, Vec<_>>::new();
    let mut starts = input.starts.iter().peekable();
    let mut reader = quick_xml::Reader::from_reader(input.bytes.as_ref());
    loop {
        let at = reader.buffer_position() as usize;
        match reader
            .read_event()
            .map_err(|e| EngineError::new("invalid_xml", "docbook", e.to_string()))?
        {
            Event::Empty(_) | Event::Start(_) => {
                let (id, para) = ids.next().ok_or_else(|| {
                    EngineError::new("invalid_hub", "docbook", "Hub element ownership")
                })?;
                if para && starts.peek().is_some_and(|r| r.0 == at) {
                    let (_, source) = starts.next().unwrap();
                    crate::xml::charge(&mut budget, 80, "DocBook exact paragraph ownership")?;
                    result.entry(*source).or_default().push(id);
                }
            }
            Event::Eof => break,
            _ => (),
        }
    }
    if starts.next().is_some() || ids.next().is_some() {
        return Err(EngineError::new(
            "invalid_hub",
            "docbook",
            "Unbound endnote paragraph start",
        ));
    }
    Ok(result)
}

pub(super) struct Ownership(BTreeMap<SafeInteger, Vec<usize>>);
pub(super) fn ownership(input: &Prepared, doc: &Node) -> R<Ownership> {
    Ok(Ownership(owned_paragraphs(input, doc)?))
}

pub(super) fn relocate(
    doc: &mut Node,
    h: &HubDocument,
    g: &ReferenceGraph,
    ownership: Ownership,
    diags: &mut Vec<Diagnostic>,
) -> R<()> {
    let mut owned = ownership.0;
    let mut budget = h.limits.max_artifact_bytes.get();
    crate::xml::charge(
        &mut budget,
        (h.draft.references.elements.len() as u64).saturating_mul(96),
        "DocBook note identities",
    )?;
    let sources: BTreeMap<_, _> = h
        .draft
        .references
        .elements
        .iter()
        .filter(|r| r.role == Some("hub:endnote") || r.remap == Some("EndnoteRange"))
        .filter_map(|r| r.id.as_deref().map(|id| (id, r)))
        .collect();
    let mut calls: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut anchors = BTreeSet::new();
    let mut external = BTreeSet::new();
    doc.visit(&mut |n| {
        if n.is("anchor")
            && n.get(None, "role") == Some("hub:endnote")
            && let Some(id) = n.get(Some(XML), "id")
        {
            // Authored annotations may use the same role. Only a retained
            // native body participates in relocation or satisfies a native call.
            let Some((key, reference)) = sources.get_key_value(id) else {
                return Ok(());
            };
            if reference.role != Some("hub:endnote") {
                return Ok(());
            }
            crate::xml::charge(&mut budget, 64, "DocBook note anchors")?;
            anchors.insert(*key);
        }
        Ok(())
    })?;
    doc.visit(&mut |n| {
        if n.is("link") && n.get(None, "remap") == Some("EndnoteRange") {
            let target = n.get(None, "linkend").filter(|id| anchors.contains(*id));
            let Some(target) = target else {
                let mut err = issue(
                    g,
                    n.get(Some(XML), "id")
                        .and_then(|id| sources.get(id).map(|r| r.source_node)),
                    "unresolved_note",
                    "Endnote call has no addressable body",
                );
                err.severity = Severity::Error;
                return Err(EngineError::Diagnostic(Box::new(err)));
            };
            crate::xml::charge(&mut budget, 96, "DocBook note calls")?;
            calls
                .entry(*anchors.get(target).unwrap())
                .or_default()
                .push(n.id);
        } else if n.get(None, "remap") != Some("EndnoteMarker") {
            if let Some(id) = n.get(None, "linkend") {
                if let Some((key, _)) = sources.get_key_value(id) {
                    crate::xml::charge(&mut budget, 64, "DocBook external note identities")?;
                    external.insert(*key);
                }
            }
            if let Some(id) = n
                .get(Some("http://www.w3.org/1999/xlink"), "href")
                .and_then(|v| v.strip_prefix('#'))
            {
                if let Some((key, _)) = sources.get_key_value(id) {
                    crate::xml::charge(&mut budget, 64, "DocBook external note identities")?;
                    external.insert(*key);
                }
            }
        }
        Ok(())
    })?;
    let mut move_para = BTreeMap::new();
    for target in anchors {
        let reference = sources.get(target);
        let source = reference.map(|r| r.source_node);
        if !calls.contains_key(&target) {
            diags.push(issue(
                g,
                source,
                "docbook_orphan_endnote",
                &format!("Retained uncalled endnote {target}"),
            ));
            continue;
        }
        let placement = reference.map(|r| r.placement);
        let paras = placement
            .and_then(|at| owned.remove(&at))
            .unwrap_or_default();
        if paras.is_empty() {
            let mut d = issue(
                g,
                source,
                "unresolved_note",
                "Endnote body has no paragraph receiver",
            );
            d.severity = Severity::Error;
            return Err(EngineError::Diagnostic(Box::new(d)));
        }
        for p in paras {
            crate::xml::charge(&mut budget, 64, "DocBook owned paragraph index")?;
            if move_para.insert(p, target).is_some() {
                let mut d = issue(
                    g,
                    source,
                    "unresolved_note",
                    "A receiver paragraph belongs to multiple note targets",
                );
                d.severity = Severity::Error;
                return Err(EngineError::Diagnostic(Box::new(d)));
            }
        }
    }
    // Select a real defining call outside every note. Internal calls may
    // reference that definition but cannot themselves contain another footnote.
    #[derive(Default)]
    struct Plan<'a> {
        definitions: BTreeMap<&'a str, usize>,
        related: BTreeSet<&'a str>,
    }
    let mut plan = Plan::default();
    fn locate<'a>(
        node: &Node,
        inside: bool,
        parent_owner: Option<&'a str>,
        owners: &BTreeMap<usize, &'a str>,
        calls: &BTreeMap<&'a str, Vec<usize>>,
        plan: &mut Plan<'a>,
    ) -> Option<&'a str> {
        let owner = owners.get(&node.id).copied().or(parent_owner);
        if node.is("footnote") && owner.is_some() {
            return owner;
        }
        let inside = inside || node.is("footnote") || owner.is_some();
        if node.is("link")
            && node.get(None, "remap") == Some("EndnoteRange")
            && let Some((target, _)) = node
                .get(None, "linkend")
                .and_then(|id| calls.get_key_value(id))
        {
            if inside {
                plan.related.insert(*target);
                if let Some(owner) = owner {
                    plan.related.insert(owner);
                }
            } else {
                plan.definitions.entry(*target).or_insert(node.id);
            }
        }
        for child in &node.children {
            if let Some(owner) = locate(child, inside, owner, owners, calls, plan) {
                return Some(owner);
            }
        }
        None
    }
    if let Some(target) = locate(doc, false, None, &move_para, &calls, &mut plan) {
        let mut diagnostic = issue(
            g,
            sources.get(target).map(|r| r.source_node),
            "unrepresentable_note_relation",
            &format!("Endnote {target} contains a native footnote"),
        );
        diagnostic.severity = Severity::Error;
        return Err(EngineError::Diagnostic(Box::new(diagnostic)));
    }
    let Plan {
        definitions,
        related,
    } = plan;
    for &target in calls.keys() {
        if !definitions.contains_key(target) {
            let call =
                h.draft.references.elements.iter().find(|r| {
                    r.remap == Some("EndnoteRange") && r.linkend.as_deref() == Some(target)
                });
            let mut d = issue(
                g,
                call.map(|r| r.source_node),
                "unrepresentable_note_relation",
                &format!(
                    "Endnote call {} targets {target} exclusively inside another note",
                    call.and_then(|r| r.id.as_deref()).unwrap_or("")
                ),
            );
            d.severity = Severity::Error;
            return Err(EngineError::Diagnostic(Box::new(d)));
        }
    }
    let call_count = calls.values().map(Vec::len).sum::<usize>();
    crate::xml::charge(
        &mut budget,
        (call_count as u64)
            .saturating_mul(192)
            .saturating_add((move_para.len() as u64).saturating_mul(96)),
        "DocBook note reconciliation indexes",
    )?;
    let mut pending_calls: BTreeMap<_, _> = calls
        .iter()
        .flat_map(|(&target, uses)| uses.iter().map(move |&id| (id, target)))
        .collect();
    let mut addressable: BTreeSet<_> = calls
        .iter()
        .filter(|(target, uses)| {
            uses.len() > 1 || related.contains(**target) || external.contains(**target)
        })
        .map(|(&target, _)| target)
        .collect();
    let sites = move_para
        .keys()
        .copied()
        .chain(definitions.values().copied())
        .collect();
    let scopes = super::serialize::selected_scopes(doc, &sites, &mut budget)?;
    let mut bodies = BTreeMap::<&str, Vec<Node>>::new();
    doc.edit(&mut |n| {
        let mut kept = vec![];
        for mut c in std::mem::take(&mut n.children) {
            if c.is("link") && c.get(None, "remap") == Some("EndnoteRange") {
                let target = *calls
                    .get_key_value(c.get(None, "linkend").unwrap())
                    .unwrap()
                    .0;
                let namespaces = std::mem::take(&mut c.namespaces);
                let call = c.get(Some(XML), "id");
                crate::xml::charge(
                    &mut budget,
                    (256 + target.len() + call.map_or(0, str::len)) as u64,
                    "DocBook note markup",
                )?;
                let uses = &calls[target];
                let first = c.id == definitions[target];
                let mut note = Node::element(if first { "footnote" } else { "footnoteref" });
                note.id = c.id;
                // The replacement inherits the call site's exact namespace environment.
                note.namespaces = namespaces;
                if let XmlNodeKind::Element { name, .. } = &mut note.kind {
                    name.prefix = c.name().and_then(|q| q.prefix.clone());
                }
                if first {
                    note.set("endnote", "1".into());
                    if uses.len() > 1 || related.contains(target) || external.contains(target) {
                        set_id(&mut note, target);
                    }
                } else {
                    note.set("linkend", target.into());
                }
                if let Some(id) = call
                    && (uses.len() > 1 || related.contains(target) || external.contains(id))
                {
                    if note.get(Some(XML), "id").is_some() {
                        let mut a = Node::element("anchor");
                        set_id(&mut a, id);
                        kept.push(a)
                    } else {
                        set_id(&mut note, id);
                    }
                }
                c = note;
            }
            kept.push(c)
        }
        n.children = kept;
        Ok(())
    })?;
    doc.edit(&mut |n| {
        let mut kept = vec![];
        for mut c in std::mem::take(&mut n.children) {
            if c.is("anchor")
                && c.get(None, "role") == Some("hub:endnote")
                && c.get(Some(XML), "id")
                    .is_some_and(|id| calls.contains_key(id))
            {
                continue;
            }
            if let Some(t) = move_para.get(&c.id) {
                let destination = &scopes[&definitions[t]];
                for (prefix, uri) in &scopes[&c.id] {
                    if destination.get(prefix) != Some(uri)
                        && !c.namespaces.iter().any(|d| &d.prefix == prefix)
                    {
                        crate::xml::charge(
                            &mut budget,
                            (64 + prefix.len() + uri.len()) as u64,
                            "DocBook moved paragraph bindings",
                        )?;
                        c.namespaces.push(NamespaceDeclaration {
                            prefix: prefix.clone(),
                            uri: uri.clone(),
                        });
                    }
                }
                c.edit(&mut |n| {
                    n.children.retain(|v| {
                        !(v.is("link") && v.get(None, "remap") == Some("EndnoteMarker"))
                    });
                    Ok(())
                })?;
                if let XmlNodeKind::Element { attributes, .. } = &mut c.kind {
                    attributes.retain(|a| {
                        a.name.namespace.as_deref() == Some(XML) && a.name.local == "id"
                    });
                }
                bodies.entry(*t).or_default().push(c);
            } else {
                kept.push(c)
            }
        }
        n.children = kept;
        Ok(())
    })?;
    let mut pending: BTreeMap<_, _> = definitions
        .into_iter()
        .map(|(target, id)| (id, target))
        .collect();
    let reconciliation_error = |target: &str, reason: &str| {
        let mut diagnostic = issue(
            g,
            sources.get(target).map(|r| r.source_node),
            "unrepresentable_note_relation",
            &format!("{reason}: {target}"),
        );
        diagnostic.severity = Severity::Error;
        EngineError::Diagnostic(Box::new(diagnostic))
    };
    doc.edit(&mut |n| {
        if let Some(target) = pending.remove(&n.id) {
            n.children = bodies
                .remove(target)
                .ok_or_else(|| reconciliation_error(target, "Unavailable planned note body"))?;
        }
        Ok(())
    })?;
    doc.visit(&mut |n| {
        if let Some(target) = pending_calls.remove(&n.id) {
            if n.is("footnote")
                && (!addressable.contains(target) || n.get(Some(XML), "id") == Some(target))
            {
                addressable.remove(target);
            } else if !n.is("footnoteref") || n.get(None, "linkend") != Some(target) {
                return Err(reconciliation_error(
                    target,
                    "Changed planned note relation",
                ));
            }
        }
        Ok(())
    })?;
    if let Some(&target) = addressable
        .iter()
        .next()
        .or_else(|| pending_calls.values().next())
        .or_else(|| pending.values().next())
        .or_else(|| bodies.keys().next())
    {
        return Err(reconciliation_error(target, "Unconsumed note relation"));
    }
    doc.edit(&mut |n| {
        if n.is("footnote") {
            n.edit(&mut |parent| {
                parent.children.retain_mut(|c| {
                    if let Some(v) = c.value() {
                        if let Some(v) = text::inline_text(v, text::InlinePolicy::Wrapper) {
                            c.kind = XmlNodeKind::Text { value: v };
                            true
                        } else {
                            false
                        }
                    } else {
                        true
                    }
                });
                Ok(())
            })?;
        }
        text::trim_around(n, "footnote");
        Ok(())
    })
}
