use super::*;

fn segment(
    block: &mut NoteBlock,
    i: usize,
    range: Option<DecodedRange>,
    b: &mut Budget,
) -> Result<()> {
    b.indexes(2)?;
    block.content.push(NoteContent {
        node: safe(i),
        range,
    });
    Ok(())
}
fn finish(blocks: &mut Vec<NoteBlock>, block: &mut NoteBlock, b: &mut Budget) -> Result<()> {
    b.indexes(1)?;
    blocks.push(std::mem::take(block));
    Ok(())
}
fn note(g: &mut Builder, i: usize, kind: NoteKind, b: &mut Budget) -> Result<NativeNote> {
    let t = g.tree;
    let mut blocks = Vec::new();
    let mut block = NoteBlock::default();
    let mut j = i + 1;
    let mut paragraph = None;
    let object = |name: &str| {
        geometry::object(name)
            || matches!(
                name,
                "Note" | "Footnote" | "EndnoteRange" | "Table" | "Image" | "EPS" | "PDF" | "WMF"
            )
    };
    let mut scan = i + 1;
    let mut has_break = false;
    while scan < t.nodes[i].end {
        b.work(1)?;
        if t.name(scan) == "Br" {
            has_break = true;
            break;
        }
        scan = if object(t.name(scan)) || t.name(scan) == "Properties" {
            t.nodes[scan].end
        } else {
            scan + 1
        };
    }
    while j < t.nodes[i].end {
        b.work(1)?;
        match t.name(j) {
            "Properties" => {
                j = t.nodes[j].end;
                continue;
            }
            name if object(name) => {
                segment(&mut block, j, None, b)?;
                j = t.nodes[j].end;
                continue;
            }
            "ParagraphStyleRange" => {
                if !has_break && paragraph.is_some() && !block.content.is_empty() {
                    finish(&mut blocks, &mut block, b)?;
                }
                paragraph = Some(j);
            }
            "Br" => finish(&mut blocks, &mut block, b)?,
            "TextVariableInstance" | "Endnote" | "PageReference" => {
                segment(&mut block, j, None, b)?
            }
            _ if t.nodes[j].parent.is_some_and(|p| t.name(p) == "Content") => {
                match &t.nodes[j].xml.kind {
                    XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => {
                        b.work(value.len())?;
                        let mut start = 0;
                        let mut end = 0;
                        for c in value.chars() {
                            if c == '\u{2029}' {
                                if start < end {
                                    segment(&mut block, j, Some(paragraphs::range(start, end)), b)?;
                                }
                                finish(&mut blocks, &mut block, b)?;
                                start = end + 1;
                            }
                            end += 1;
                        }
                        if start < end {
                            segment(&mut block, j, Some(paragraphs::range(start, end)), b)?;
                        }
                    }
                    XmlNodeKind::ProcessingInstruction { target, data } => {
                        segment(&mut block, j, None, b)?;
                        if kind == NoteKind::Endnote
                            && target == "ACE"
                            && data.as_deref() == Some("4")
                        {
                            let mut dest = unique(
                                t.attr(i, "SourceEndnote")
                                    .and_then(|id| t.ids.get(&("Endnote", id))),
                            );
                            if let ReferenceTarget::Internal { node } = dest
                                && (t.attr(i, "Self").is_none()
                                    || t.attr(node.get() as usize, "EndnoteTextRange")
                                        != t.attr(i, "Self"))
                            {
                                dest = missing("wrong_endnote_backlink");
                            }
                            g.edge(j, Some(i), ReferenceUse::EndnoteBacklink, dest, None, b)?;
                        }
                    }
                    _ => (),
                }
            }
            _ => (),
        }
        j += 1;
    }
    if !block.content.is_empty() {
        finish(&mut blocks, &mut block, b)?;
    }
    let mut attr = |k| t.attr(i, k).map(|s| b.string(s)).transpose();
    Ok(NativeNote {
        node: safe(i),
        kind,
        blocks,
        author: attr("UserName")?,
        created: attr("CreationDate")?,
        modified: attr("ModificationDate")?,
    })
}
pub(super) fn build(g: &mut Builder, relations: &[SourceRelation], b: &mut Budget) -> Result<()> {
    let t = g.tree;
    for (i, _) in t.nodes.iter().enumerate() {
        if t.name(i) == "RestartEndnoteNumbering"
            && t.nodes[i]
                .parent
                .and_then(|p| t.nodes[p].parent)
                .is_some_and(|p| {
                    t.name(p) == "EndnoteOption"
                        && t.nodes[p].parent.is_some_and(|d| t.name(d) == "Document")
                })
        {
            g.graph.restart_endnotes = text(t, i, b)? != "Continuous";
        }
    }
    for r in relations {
        let i = r.source.get() as usize;
        let kind = match r.kind {
            RelationKind::Footnote => {
                g.edge(i, None, ReferenceUse::FootnoteCall, internal(i), None, b)?;
                NoteKind::Footnote
            }
            RelationKind::Endnote => {
                let target = unique(
                    t.attr(i, "EndnoteTextRange")
                        .and_then(|id| t.ids.get(&("EndnoteRange", id))),
                );
                g.edge(i, None, ReferenceUse::EndnoteCall, target, r.number, b)?;
                continue;
            }
            RelationKind::EndnoteRange => NoteKind::Endnote,
            RelationKind::PaginationNote => NoteKind::Pagination,
            RelationKind::RevisionNote => NoteKind::Revision,
            _ => continue,
        };
        b.records(1)?;
        g.node(i, b)?;
        let result = note(g, i, kind, b)?;
        g.graph.notes.push(result);
    }
    Ok(())
}
