use super::*;
pub(crate) fn compound(c: &CompoundDocument, p: &Package, w: &mut Writer) -> Result<()> {
    let mut budget = Budget(p.metadata.limits.max_artifact_bytes.get());
    let source = Source::new(c, p, &mut budget)?;
    source_range(c, p, &source, 0..c.nodes.len(), w, &mut budget)
}
pub(super) fn source_range(
    c: &CompoundDocument,
    p: &Package,
    source: &Source,
    range: std::ops::Range<usize>,
    w: &mut Writer,
    budget: &mut Budget,
) -> Result<()> {
    let mut stack = Vec::<(usize, String, Space)>::new();
    let start = range.start;
    budget.charge(range.len().saturating_mul(32))?;
    let mut pending: Vec<_> = range
        .rev()
        .filter(|&i| c.nodes[i].parent.is_none_or(|p| (p.get() as usize) < start))
        .map(|i| (i, false))
        .collect();
    while let Some((i, field)) = pending.pop() {
        let v = &c.nodes[i];
        let parent = if field {
            Some(i)
        } else {
            v.parent.map(|v| v.get() as usize).filter(|p| *p >= start)
        };
        while stack.last().map(|x| x.0) != parent {
            let (j, name, _) = stack
                .pop()
                .ok_or_else(|| invalid("Invalid compound tree"))?;
            w.close(&name)?;
            post_compound(c, p, j, w)?;
        }
        if field {
            w.raw("<MathToolsML>")?;
            w.text(source.attr(i, "MathToolsML").unwrap())?;
            w.close("MathToolsML")?;
            continue;
        }
        let (part, n) = c.source(p, i);
        if n.attribute(None, "MathToolsML").is_some() {
            pending.extend(
                source.children[i]
                    .iter()
                    .rev()
                    .filter(|&&j| source.name(j) != "Properties")
                    .map(|&j| (j, false)),
            );
            pending.push((i, true));
            pending.extend(
                source.children[i]
                    .iter()
                    .rev()
                    .filter(|&&j| source.name(j) == "Properties")
                    .map(|&j| (j, false)),
            );
        } else {
            pending.extend(source.children[i].iter().rev().map(|&j| (j, false)));
        }

        if let Some(q) = n.element_name() {
            let mut a = Attrs::new();
            if let Some(v) = &v.xml_base {
                a.insert("xml:base".into(), v.clone());
                a.insert("xmlns:idml2xml".into(), IDML.into());
            }
            if let Some(path) = &v.source_path {
                budget.charge(path.len())?;
                a.insert("srcpath".into(), path.clone());
            }
            if i == start && start != 0 {
                a.extend(bindings(c, p, i, budget)?);
            }
            if q.local == "BasedOn"
                && v.parent
                    .is_some_and(|p| source.name(p.get() as usize) == "Properties")
            {
                let text = source.text(i, budget)?;
                budget.charge(text.len().saturating_mul(10))?;
                let sne = crate::names::unescape_style(&text).0;
                a.insert("idml2xml:rst".into(), crate::names::remove_style_type(&sne));
                a.insert("idml2xml:sne".into(), sne);
            }
            for attr in n.attributes() {
                if attr.name.namespace.is_none()
                    && ((attr.name.local == "Self"
                        && matches!(
                            q.local.as_str(),
                            "ParagraphStyle"
                                | "CharacterStyle"
                                | "CellStyle"
                                | "ObjectStyle"
                                | "TableStyle"
                        ))
                        || (!part.ends_with("/Styles.xml")
                            && matches!(
                                attr.name.local.as_str(),
                                "AppliedParagraphStyle"
                                    | "AppliedCharacterStyle"
                                    | "AppliedObjectStyle"
                                    | "AppliedCellStyle"
                                    | "AppliedTableStyle"
                            )))
                {
                    budget.charge(attr.value.len().saturating_mul(10))?;
                    let sne = crate::names::unescape_style(&attr.value).0;
                    a.insert("idml2xml:rst".into(), crate::names::remove_style_type(&sne));
                    a.insert("idml2xml:sne".into(), sne);
                }
            }
            let space = Space::element(
                c,
                p,
                i,
                q,
                stack.last().map_or(Space::default(), |x| x.2),
                budget,
            )?;
            let tag = native_start(w, n, &a)?;
            stack.push((i, tag, space));
        } else {
            if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = &n.kind
                && !stack.last().map_or(Space::default(), |x| x.2).retain(value)
            {
                continue;
            }
            w.leaf(n)?;
        }
    }
    while let Some((j, q, _)) = stack.pop() {
        w.close(&q)?;
        post_compound(c, p, j, w)?;
    }
    Ok(())
}
fn post_compound(c: &CompoundDocument, p: &Package, i: usize, w: &mut Writer) -> Result<()> {
    let (_, n) = c.source(p, i);
    if n.element_name()
        .is_some_and(|q| q.namespace.is_none() && q.local == "NumberingRestartPolicies")
        && c.nodes[i]
            .parent
            .and_then(|j| c.nodes[j.get() as usize].parent)
            .is_some_and(|j| {
                c.source(p, j.get() as usize)
                    .1
                    .element_name()
                    .is_some_and(|q| q.local == "ParagraphStyle")
            })
    {
        for k in ["LowerLevel", "UpperLevel"] {
            let tag = format!("idml2xml:NumberingRestartPolicies{k}");
            w.start(&tag, &Attrs::new())?;
            w.text(n.attribute(None, k).unwrap_or(""))?;
            w.close(&tag)?;
        }
    }
    Ok(())
}
pub(super) fn bindings(
    c: &CompoundDocument,
    p: &Package,
    i: usize,
    b: &mut Budget,
) -> Result<Attrs> {
    let view = &c.nodes[i];
    let arena = &p.xml[&c.parts[view.part.get() as usize]];
    let mut at = Some(view.source_node);
    let mut a = Attrs::new();
    while let Some(i) = at {
        b.charge(1)?;
        let n = &arena.nodes[i.get() as usize];
        for ns in &n.namespace_declarations {
            b.charge(96 + ns.prefix.len() + ns.uri.len())?;
            a.entry(declaration(&ns.prefix))
                .or_insert_with(|| ns.uri.clone());
        }
        at = n.parent;
    }
    Ok(a)
}
