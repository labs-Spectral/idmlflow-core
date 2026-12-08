use super::*;
pub(crate) fn sorted(
    c: &CompoundDocument,
    s: &ResolvedSource,
    p: &Package,
    w: &mut Writer,
    preview: bool,
    ctx: &SourceContext,
) -> Result<()> {
    let mut b = Budget(p.metadata.limits.max_artifact_bytes.get());
    let source = Source::new(c, p, &mut b)?;
    if preview {
        w.raw("<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>")?;
        if let Some(n) = &ctx.basename {
            w.text(n)?;
            w.raw(".idml")?;
        }
        w.raw("</title></head><body>")?;
    } else {
        let root = c
            .nodes
            .iter()
            .enumerate()
            .find(|(i, _)| c.source(p, *i).1.element_name().is_some())
            .ok_or_else(|| invalid("Missing document"))?
            .0;
        let mut a = header::root_attrs(&source, false, &mut b)?;
        a.insert("xmlns:idml2xml".into(), IDML.into());
        native_start(w, c.source(p, root).1, &a)?;
        header::write(c, s, p, &source, false, w, &mut b)?;
    }
    let mut stack = Vec::<(usize, Option<String>, bool, Space)>::new();
    let mut ordered = Vec::<(usize, Option<usize>)>::new();
    if preview {
        for start in &s.backing_stories {
            let i = start.get() as usize;
            let offset = ordered.len();
            b.charge((source.end[i] - i).saturating_mul(32))?;
            for j in i..source.end[i] {
                ordered.push((
                    j,
                    if j == i {
                        None
                    } else {
                        c.nodes[j].parent.map(|p| offset + (p.get() as usize - i))
                    },
                ));
            }
        }
    }
    let layers: BTreeMap<_, _> = source
        .layers
        .iter()
        .filter_map(|&i| Some((source.attr(i, "Self")?, source.attr(i, "Name")?)))
        .collect();
    let offset = ordered.len();
    b.charge(s.ordered_nodes.len().saturating_mul(32))?;
    ordered.extend(s.ordered_nodes.iter().map(|n| {
        (
            n.node.get() as usize,
            n.parent.map(|p| offset + p.get() as usize),
        )
    }));
    let fields = fields::Fields::new(s, &source, c, p);
    let remove = fields.omissions(&mut b)?;
    let mut attrs = BTreeMap::new();
    let mut exits = BTreeMap::<usize, Vec<usize>>::new();
    let mut physical = BTreeMap::new();
    b.charge(s.math_tools_fields.len().saturating_mul(128))?;
    for (k, f) in s.math_tools_fields.iter().enumerate() {
        let owner = offset + f.owner_placement.get() as usize;
        let at = offset + f.field_placement.get() as usize;
        match f.kind {
            MathSourceKind::MathToolsAttribute => {
                attrs.insert(owner, k);
            }
            MathSourceKind::MathToolsProperty => {
                exits.entry(owner).or_default().push(k);
                physical.insert(at, None);
            }
            MathSourceKind::MathToolsElement => {
                physical.insert(at, Some(k));
            }
            MathSourceKind::EmbeddedWmf => unreachable!(),
        }
    }
    let write_fields =
        |attrs: &mut BTreeMap<usize, usize>, at, w: &mut Writer, b: &mut Budget| -> Result<()> {
            if let Some(k) = attrs.remove(&at) {
                fields.write(k, preview, w, b)?;
            }
            if let Some(ks) = exits.get(&at) {
                for &k in ks {
                    fields.write(k, preview, w, b)?;
                }
            }
            Ok(())
        };
    for (i, (j, parent)) in ordered.into_iter().enumerate() {
        if i.checked_sub(offset).and_then(|j| remove.get(j)) == Some(&true) {
            continue;
        }
        while stack.last().map(|x| x.0) != parent {
            let (at, q, _, _) = stack
                .pop()
                .ok_or_else(|| invalid("Invalid placement tree"))?;
            write_fields(&mut attrs, at, w, &mut b)?;
            if let Some(q) = q {
                w.close(&q)?;
            }
        }
        let (_, n) = c.source(p, j);
        let hidden = stack.last().is_some_and(|x| x.2);
        if let Some(parent) = parent
            && !n.element_name().is_some_and(|q| q.local == "Properties")
            && let Some(k) = attrs.remove(&parent)
        {
            fields.write(k, preview, w, &mut b)?;
        }
        if let Some(k) = physical.get(&i) {
            if let Some(k) = k {
                fields.write(*k, preview, w, &mut b)?;
            }
            stack.push((i, None, true, Space::default()));
            continue;
        }
        if let Some(q) = n.element_name() {
            let local = q.local.as_str();
            let hidden = hidden
                || (preview
                    && matches!(
                        local,
                        "Properties" | "StoryPreference" | "EndnoteOption" | "InCopyExportOption"
                    ));
            let tag = if hidden {
                None
            } else if preview {
                let mapped = match local {
                    "TextFrame" | "Rectangle" | "Story" => Some("div"),
                    "ParagraphStyleRange" => Some("p"),
                    "CharacterStyleRange" => Some("span"),
                    "Br" => Some("br"),
                    _ => None,
                };
                if let Some(name) = mapped {
                    w.open(name)?;
                    let class = match local {
                        "TextFrame" | "Rectangle" => n
                            .attribute(None, "AppliedObjectStyle")
                            .map(|v| v.strip_prefix("ObjectStyle/").unwrap_or(v)),
                        "CharacterStyleRange" => n.attribute(None, "AppliedCharacterStyle"),
                        "ParagraphStyleRange" => n.attribute(None, "AppliedParagraphStyle"),
                        _ => None,
                    };
                    if let Some(v) = class {
                        w.attr("class", v)?;
                    }
                    w.raw(">")?;
                }
                mapped.map(str::to_string)
            } else {
                let mut a = bindings(c, p, j, &mut b)?;
                let normal_frame = local == "TextFrame" && !s.effects.fixed_layout;
                for attr in n.attributes() {
                    let k = &attr.name.local;
                    match k.as_str() {
                        "MathToolsML" => continue,
                        "ItemLayer" if attr.value != "n" => {
                            a.insert(
                                "idml2xml:layer".into(),
                                layers
                                    .get(attr.value.as_str())
                                    .copied()
                                    .unwrap_or("")
                                    .into(),
                            );
                        }
                        "AppliedObjectStyle" if attr.value != "n" => {
                            b.charge(attr.value.len())?;
                            a.insert(
                                "idml2xml:objectstyle".into(),
                                attr.value
                                    .strip_prefix("ObjectStyle/")
                                    .unwrap_or(&attr.value)
                                    .replace("%3a", ":"),
                            );
                        }
                        _ if !normal_frame || k == "Self" => {
                            b.charge(96 + k.len() + attr.value.len())?;
                            a.insert(qualified(&attr.name), attr.value.clone());
                        }
                        _ => (),
                    }
                    if matches!(
                        k.as_str(),
                        "AppliedParagraphStyle"
                            | "AppliedCharacterStyle"
                            | "AppliedTableStyle"
                            | "AppliedCellStyle"
                    ) {
                        b.charge(attr.value.len().saturating_mul(10))?;
                        let sne = crate::names::unescape_style(&attr.value).0;
                        a.insert("idml2xml:rst".into(), crate::names::remove_style_type(&sne));
                        a.insert("idml2xml:sne".into(), sne);
                    }
                }
                if let Some(v) = &c.nodes[j].source_path {
                    a.insert("srcpath".into(), v.clone());
                }
                let tag = qualified(q);
                w.start(&tag, &a)?;
                Some(tag)
            };
            let space = Space::element(
                c,
                p,
                j,
                q,
                stack.last().map_or(Space::default(), |x| x.3),
                &mut b,
            )?;
            stack.push((i, tag, hidden, space));
        } else if !hidden {
            if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = &n.kind {
                let space = stack.last().map_or(Space::default(), |x| x.3);
                if preview && space.content {
                    for (i, s) in value.split('\u{2028}').enumerate() {
                        if i > 0 {
                            w.raw("<br/>")?;
                        }
                        w.text(s)?;
                    }
                } else if space.retain(value) {
                    w.text(value)?;
                }
            } else if !preview {
                w.leaf(n)?;
            }
        }
    }
    while let Some((at, q, _, _)) = stack.pop() {
        write_fields(&mut attrs, at, w, &mut b)?;
        if let Some(q) = q {
            w.close(&q)?;
        }
    }
    if preview {
        w.raw("</body></html>")
    } else {
        w.close("Document")
    }
}
