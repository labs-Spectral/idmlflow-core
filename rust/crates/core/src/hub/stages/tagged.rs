use super::*;
pub(crate) fn tagged(
    c: &CompoundDocument,
    s: &ResolvedSource,
    t: &TaggedDocument,
    p: &Package,
    w: &mut Writer,
) -> Result<()> {
    let mut stack = Vec::<(usize, String)>::new();
    let mut b = Budget(p.metadata.limits.max_artifact_bytes.get());
    let source = Source::new(c, p, &mut b)?;
    let fields = fields::Fields::new(s, &source, c, p);
    let remove = fields.omissions(&mut b)?;
    b.charge(t.math_tools_fields.len().saturating_mul(96))?;
    let mut slots = BTreeMap::<(usize, Option<usize>), Vec<usize>>::new();
    for f in &t.math_tools_fields {
        slots
            .entry((
                f.attachment.parent.get() as usize,
                f.attachment.before.map(|j| j.get() as usize),
            ))
            .or_default()
            .push(f.field.get() as usize);
    }
    // SeparateParagraphs-slice copies a split CSR's Properties in front of each
    // selected content leaf. Reuse the physical source owners retained by the field index.
    let mut first_paragraph = BTreeMap::new();
    let mut split = BTreeSet::new();
    for (para, range) in s.paragraphs.iter().enumerate() {
        for f in &range.math_tools_ranges {
            let owner = s.math_tools_fields[f.field.get() as usize].owner_placement;
            b.charge(48)?;
            if first_paragraph
                .insert(owner, para)
                .is_some_and(|prior| prior != para)
            {
                split.insert(owner);
            }
        }
    }
    let insert = |key: (usize, Option<usize>), w: &mut Writer, b: &mut Budget| -> Result<()> {
        if let Some(ks) = slots.get(&key) {
            for &k in ks {
                fields.write(k, false, w, b)?;
            }
            if let Some(j) = key.1
                && t.nodes[j].run.is_some()
            {
                let field = &s.math_tools_fields[*ks.last().unwrap()];
                if split.contains(&field.owner_placement) {
                    let owner = s.ordered_nodes[field.owner_placement.get() as usize]
                        .node
                        .get() as usize;
                    for &prop in &source.children[owner] {
                        if source.name(prop) == "Properties" {
                            let q = native_start(w, source.xml[prop], &Attrs::new())?;
                            for &child in &source.children[prop] {
                                if source.name(child) != "MathToolsML" {
                                    source_range(c, p, &source, child..source.end[child], w, b)?;
                                }
                            }
                            w.close(&q)?;
                        }
                    }
                }
            }
        }
        Ok(())
    };
    let shape = |name: &str| {
        matches!(
            name,
            "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "MultiStateObject"
        )
    };
    let graphic = |name: &str| matches!(name, "Image" | "EPS" | "PDF" | "WMF");
    let finish = |i: usize, w: &mut Writer, b: &mut Budget| -> Result<()> {
        let Some(src) = t.nodes[i].source_node.map(|j| j.get() as usize) else {
            return Ok(());
        };
        if t.nodes[i].origin != TagOrigin::Native {
            return Ok(());
        }
        if shape(source.name(src)) {
            for &g in &source.children[src] {
                if matches!(source.name(g), "Image" | "EPS") {
                    for props in source
                        .properties(g)
                        .filter(|&p| source.name(p) == "Contents")
                    {
                        source_range(c, p, &source, props..source.end[props], w, b)?;
                    }
                }
            }
        } else if graphic(source.name(src)) {
            for &link in source.children[src]
                .iter()
                .filter(|&&j| source.name(j) == "Link")
            {
                source_range(c, p, &source, link..source.end[link], w, b)?;
            }
        }
        Ok(())
    };
    let mut prepared_only = BTreeSet::new();
    for (pi, para) in s.paragraphs.iter().enumerate() {
        if !para.math_tools_ranges.is_empty()
            && para
                .runs
                .iter()
                .all(|r| remove.get(r.placement.get() as usize) == Some(&true) || r.text.is_empty())
        {
            prepared_only.insert(pi);
        }
    }
    let mut field_paras = BTreeSet::new();
    for f in &t.math_tools_fields {
        let mut parent = Some(f.attachment.parent);
        while let Some(j) = parent {
            b.charge(1)?;
            let n = &t.nodes[j.get() as usize];
            if n.name.as_ref().is_some_and(|q| q.local == "genPara") {
                field_paras.insert(j.get() as usize);
                break;
            }
            parent = n.parent;
        }
    }
    let moved: BTreeSet<_> = s
        .math_tools_fields
        .iter()
        .filter(|f| f.kind == MathSourceKind::MathToolsProperty)
        .map(|f| s.ordered_nodes[f.field_placement.get() as usize].node)
        .collect();
    let mut omitted = None;
    for (i, n) in t.nodes.iter().enumerate() {
        if omitted.is_some_and(|start| n.parent.is_some_and(|p| p.get() as usize >= start)) {
            continue;
        }
        omitted = None;
        while stack.last().map(|x| x.0) != n.parent.map(|v| v.get() as usize) {
            let (at, q) = stack.pop().ok_or_else(|| invalid("Invalid tagged tree"))?;
            insert((at, None), w, &mut b)?;
            finish(at, w, &mut b)?;
            w.close(&q)?;
        }
        if let Some(p) = n.parent {
            insert((p.get() as usize, Some(i)), w, &mut b)?;
        }
        if n.placement.and_then(|j| remove.get(j.get() as usize)) == Some(&true) {
            omitted = Some(i);
            continue;
        }
        if n.source_node.is_some_and(|id| moved.contains(&id))
            && n.name.as_ref().is_some_and(|q| q.local == "MathToolsML")
        {
            omitted = Some(i);
            continue;
        }
        if let Some(name) = &n.name {
            let q = qualified(name);
            w.open(&q)?;
            let mut ns = if let Some(src) = n.source_node {
                bindings(c, p, src.get() as usize, &mut b)?
            } else {
                Attrs::new()
            };
            for (k, v) in &n.namespaces {
                ns.insert(declaration(k), v.clone());
            }
            if let Some(uri) = &name.namespace {
                ns.insert(
                    declaration(name.prefix.as_deref().unwrap_or("")),
                    uri.clone(),
                );
            } else {
                ns.insert("xmlns".into(), "".into());
            }
            for (prefix, uri) in [("idml2xml", IDML), ("aid", AID), ("aid5", AID5)] {
                ns.entry(declaration(prefix)).or_insert_with(|| uri.into());
            }
            let mut at = Attrs::new();
            for (k, v) in &n.attributes {
                if k == "MathToolsML" {
                    continue;
                }
                b.charge(96 + k.len() + v.len())?;
                let key =
                    if let Some((uri, l)) = k.strip_prefix('{').and_then(|k| k.split_once('}')) {
                        if uri == XML {
                            format!("xml:{l}")
                        } else {
                            let prefix = ns
                                .iter()
                                .find_map(|(k, v)| {
                                    (v == uri).then(|| k.strip_prefix("xmlns:")).flatten()
                                })
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    let mut j = 0;
                                    while ns.contains_key(&format!("xmlns:ns{j}")) {
                                        j += 1;
                                    }
                                    let prefix = format!("ns{j}");
                                    ns.insert(declaration(&prefix), uri.into());
                                    prefix
                                });
                            format!("{prefix}:{l}")
                        }
                    } else {
                        k.clone()
                    };
                at.insert(key, v.clone());
            }
            if n.origin == TagOrigin::Native
                && let Some(src) = n.source_node.map(|v| v.get() as usize)
            {
                if (shape(source.name(src)) || graphic(source.name(src)))
                    && source.attr(src, "ItemLayer").is_none()
                {
                    at.remove("idml2xml:layer");
                }
                if shape(source.name(src)) {
                    let embedded = source.children[src].iter().any(|&g| {
                        let link = source.children[g]
                            .iter()
                            .find(|&&j| source.name(j) == "Link")
                            .copied();
                        graphic(source.name(g)) && super::media::is_embedded(&source, g, link)
                    });
                    at.insert(
                        "idml2xml:rectangle-embedded-source".into(),
                        embedded.to_string(),
                    );
                }
            }
            if name.local == "genPara"
                && field_paras.contains(&i)
                && let Some(at_run) = t.nodes[i + 1..]
                    .iter()
                    .take_while(|n| n.parent.is_some_and(|p| p.get() as usize >= i))
                    .find_map(|n| n.run)
                && prepared_only.contains(&(at_run.paragraph.get() as usize))
            {
                if let Some(reason) = at.get_mut("idml2xml:reason") {
                    *reason = reason.replace("gp4", "gp5");
                }
            }
            if i == 0 {
                let root = source
                    .xml
                    .iter()
                    .find(|x| x.element_name().is_some_and(|q| q.local == "Document"))
                    .ok_or_else(|| invalid("Missing Document"))?;
                for a in root.attributes() {
                    at.insert(qualified(&a.name), a.value.clone());
                }
                at.extend(header::root_attrs(&source, true, &mut b)?);
            }
            for (k, v) in &ns {
                w.attr(k, v)?;
            }
            for (k, v) in &at {
                w.attr(k, v)?;
            }
            if let Some(path) = &n.source_path {
                w.attr("srcpath", path)?;
            }
            w.raw(">")?;
            if i == 0 {
                header::write(c, s, p, &source, true, w, &mut b)?;
            }
            stack.push((i, q));
        } else if let Some(r) = n.run {
            let r = &s.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize];
            if r.kind == RunKind::ProcessingInstruction {
                w.leaf(c.source(p, r.source_node.get() as usize).1)?;
            } else {
                w.text(&r.text)?;
            }
        } else if let Some(src) = n.source_node {
            let x = c.source(p, src.get() as usize).1;
            if x.element_name().is_none() {
                w.tagged_leaf(x, n.note_text_range, &mut b)?;
            }
        }
    }
    while let Some((at, q)) = stack.pop() {
        insert((at, None), w, &mut b)?;
        finish(at, w, &mut b)?;
        w.close(&q)?;
    }
    Ok(())
}
