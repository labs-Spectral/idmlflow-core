use super::*;
pub(crate) fn hub_out(
    h: &HubDocument,
    kind: ArtifactKind,
    ctx: &SourceContext,
    limits: &Limits,
    w: &mut Writer,
) -> Result<()> {
    use ::xml::reader::XmlEvent;
    let source = std::str::from_utf8(&h.xml).map_err(|_| invalid("Invalid Hub encoding"))?;
    let mut rendered = Writer::new(limits.max_artifact_bytes.get());
    let bytes = if ctx.basename.is_some() || ctx.archive_dir_uri.is_some() {
        let target = if kind == ArtifactKind::HubXml {
            &mut *w
        } else {
            &mut rendered
        };
        let mut at = 0;
        for &(end, slot) in &h.context_slots {
            target.raw(&source[at..end])?;
            match slot {
                HubMetadata::BasenameKeyword => {
                    if let Some(v) = &ctx.basename {
                        target.raw("<keyword role=\"source-basename\">")?;
                        target.text(v)?;
                        target.close("keyword")?;
                    }
                }
                HubMetadata::ArchiveKeyword => {
                    if let Some(v) = &ctx.archive_dir_uri {
                        target.raw("<keyword role=\"archive-dir-uri\">")?;
                        target.text(v)?;
                        target.close("keyword")?;
                    }
                }
                HubMetadata::ImageBasename => {
                    if let Some(v) = &ctx.basename {
                        for c in v
                            .chars()
                            .filter(|&c| ::xml::common::is_name_char(c) && c != ':')
                        {
                            target.raw(c.encode_utf8(&mut [0; 4]))?;
                        }
                    }
                }
                HubMetadata::EmbeddedAltDirectory => {
                    if let Some(v) = &ctx.archive_dir_uri {
                        target.text(v)?;
                    }
                }
            }
            at = end;
        }
        target.raw(&source[at..])?;
        if kind == ArtifactKind::HubXml {
            return Ok(());
        }
        std::borrow::Cow::Owned(rendered.finish())
    } else {
        if kind == ArtifactKind::HubXml {
            return w.raw(source);
        }
        std::borrow::Cow::Borrowed(h.xml.as_slice())
    };
    let mut declarations = reserve_generated(bytes.as_ref(), limits)?;
    let mut element = 0u64;
    let mut bindings = BTreeMap::<String, String>::new();
    let mut scopes = Vec::<Vec<(String, Option<String>)>>::new();
    let mut retained = Budget(limits.max_artifact_bytes.get());
    let mut stack: Vec<(String, bool, usize, bool)> = vec![];
    let text = kind == ArtifactKind::HubText;
    for event in generated_parser(limits).create_reader(bytes.as_ref()) {
        let e = event.map_err(|e| invalid(&format!("Invalid final Hub XML: {e}")))?;
        match e {
            XmlEvent::StartElement {
                name,
                attributes,
                mut namespace,
            } => {
                let local = name.local_name.as_str();
                let is_db = name.namespace.as_deref() == Some(DB);
                let hidden = stack.last().is_some_and(|s| s.1)
                    || is_db && matches!(local, "info" | "indexterm");
                if let Some(p) = stack.last_mut() {
                    p.2 += 1;
                    p.3 = is_db && matches!(local, "mediaobject" | "anchor");
                }
                let q = name
                    .prefix
                    .as_ref()
                    .map_or_else(|| local.into(), |p| format!("{p}:{local}"));
                if !text {
                    w.open(&q)?;
                    element += 1;
                    let mut changes = vec![];
                    for prefix in declarations.remove(&element).into_iter().flatten() {
                        if matches!(prefix.as_str(), "xml" | "xmlns") {
                            continue;
                        }
                        let uri = namespace.0.remove(&prefix).unwrap_or_default();
                        if bindings.get(&prefix) == Some(&uri) {
                            continue;
                        }
                        retained.charge(96 + prefix.len().saturating_mul(2) + uri.len())?;
                        w.attr(&declaration(&prefix), &uri)?;
                        let previous = bindings.insert(prefix.clone(), uri);
                        changes.push((prefix, previous));
                    }
                    scopes.push(changes);
                    for a in &attributes {
                        if kind == ArtifactKind::HubWithoutSrcpath
                            && a.name.namespace.is_none()
                            && a.name.local_name == "srcpath"
                        {
                            continue;
                        }
                        let name = a.name.prefix.as_ref().map_or_else(
                            || a.name.local_name.clone(),
                            |p| format!("{p}:{}", a.name.local_name),
                        );
                        w.attr(&name, &a.value)?;
                    }
                    w.raw(">")?;
                }
                stack.push((
                    if text && is_db && local == "para" {
                        "#para".into()
                    } else {
                        q
                    },
                    hidden,
                    0,
                    false,
                ));
            }
            XmlEvent::EndElement { name } => {
                if !text {
                    for (prefix, previous) in scopes.pop().unwrap() {
                        if let Some(uri) = previous {
                            bindings.insert(prefix, uri);
                        } else {
                            bindings.remove(&prefix);
                        }
                    }
                }
                let (q, hidden, count, sole) = stack.pop().unwrap();
                if text {
                    if q == "#para" && !hidden && count > 0 && !(count == 1 && sole) {
                        w.raw("\n")?;
                    }
                } else {
                    let close = name.prefix.as_ref().map_or_else(
                        || name.local_name.clone(),
                        |p| format!("{p}:{}", name.local_name),
                    );
                    w.close(&close)?;
                }
            }
            XmlEvent::Whitespace(v) | XmlEvent::Characters(v) | XmlEvent::CData(v) => {
                if let Some(p) = stack.last_mut() {
                    p.2 += 1;
                    p.3 = false;
                }
                if text {
                    if !stack.last().is_some_and(|s| s.1) {
                        for s in v.split('\u{ad}') {
                            w.raw(s)?;
                        }
                    }
                } else {
                    w.text(&v)?;
                }
            }
            XmlEvent::Comment(v) => {
                if let Some(p) = stack.last_mut() {
                    p.2 += 1;
                }
                if !text {
                    w.raw("<!--")?;
                    w.raw(&v)?;
                    w.raw("-->")?;
                }
            }
            XmlEvent::ProcessingInstruction { name, data } => {
                if let Some(p) = stack.last_mut() {
                    p.2 += 1;
                }
                if !text {
                    w.raw("<?")?;
                    w.raw(&name)?;
                    if let Some(d) = data {
                        w.raw(" ")?;
                        w.raw(&d)?;
                    }
                    w.raw("?>")?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}
