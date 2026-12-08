//! Compatibility tagging over the already placed paragraphs. Inline text is borrowed
//! by run reference, including when several placements reach the same physical story.
use super::*;
use std::collections::BTreeSet;

const NS: &str = "http://transpect.io/idml2xml";
const AID: &str = "http://ns.adobe.com/AdobeInDesign/4.0/";
const AID5: &str = "http://ns.adobe.com/AdobeInDesign/5.0/";

pub(super) fn index(t: &Tree, b: &mut Budget) -> Result<Vec<SourceXmlTag>> {
    let mut tags = vec![];
    for &i in &t.xml_elements {
        b.records(1)?;
        b.work(t.nodes[i].children.len())?;
        let mut attributes = vec![];
        for &c in &t.nodes[i].children {
            if t.name(c) == "XMLAttribute" {
                b.indexes(1)?;
                attributes.push(safe(c));
            }
        }
        let mut sole = false;
        if let Some(p) = t.nodes[i].parent
            && t.name(p) == "Cell"
        {
            b.work(t.nodes[p].children.len())?;
            sole = t.nodes[p]
                .children
                .iter()
                .filter(|&&c| t.nodes[c].xml.element_name().is_some())
                .count()
                == 1;
        }
        tags.push(SourceXmlTag {
            source_node: safe(i),
            attributes,
            backing: t.nodes[i].backing,
            sole_cell_child: sole,
        });
    }
    Ok(tags)
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Element {
    Root,
    Embedded(usize),
    Promoted(usize),
    MixedRange(usize),
    Paragraph(usize),
    Nested(usize, usize),
    Character(usize),
    Structure(&'static str),
    Native,
    Separator,
}
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
struct Branch {
    at: usize,
    element: Element,
}
#[derive(Copy, Clone)]
enum Action {
    Run(usize, usize),
    Break(usize),
}
#[derive(Copy, Clone)]
struct FieldAction {
    index: usize,
    /// Paragraph index and index into its math_tools_ranges.
    paragraph: Option<(usize, usize)>,
}
mod index;
use index::{View, local};
mod attributes;
mod autocorrect;
mod elements;
use elements::Output;

fn paragraph_path(
    v: &View,
    chain: &[Branch],
    anchor: usize,
    p: usize,
    member: usize,
    b: &mut Budget,
) -> Result<Vec<Branch>> {
    b.indexes(chain.len() + 4)?;
    let mut path = chain.to_vec();
    let mut embedded = false;
    for branch in &path[anchor..] {
        if let Element::Embedded(i) = branch.element
            && (v.paragraph_tags.contains(&i) || v.property(i, "aid:pstyle", b)?.is_some())
        {
            embedded = true;
            break;
        }
    }
    if !embedded || v.mixed_tagging.contains(&p) || v.pseudoparas.contains(&p) {
        let para = &v.source.paragraphs[p];
        path.insert(
            anchor,
            Branch {
                at: if para.distinct_styles.get() > 1 {
                    member
                } else {
                    para.style_placement
                        .unwrap_or(para.constituents[0].placement)
                        .get() as usize
                },
                element: Element::Paragraph(p),
            },
        );
    }
    if v.source.paragraphs[p].distinct_styles.get() > 1 {
        path.insert(
            anchor,
            Branch {
                at: v.source.paragraphs[p].placement.get() as usize,
                element: Element::MixedRange(p),
            },
        );
    }
    Ok(path)
}
fn character_path(
    v: &View,
    path: &mut Vec<Branch>,
    at: usize,
    src: usize,
    style: &str,
    repeated_nested_style: bool,
    b: &mut Budget,
) -> Result<()> {
    let attrs = v.xml(src).attributes();
    b.work(attrs.len())?;
    let has_local = v.with_properties.contains(&src)
        || attrs
            .iter()
            .any(|a| a.name.namespace.is_none() && a.name.local != "AppliedCharacterStyle");
    let merged = path.last().is_some_and(
        |br| matches!(br.element,Element::Embedded(owner) if v.sole_span.get(&owner)==Some(&src)),
    );
    if !merged
        && (has_local
            || style != "CharacterStyle/$ID/[No character style]" && !repeated_nested_style)
    {
        path.push(Branch {
            at: v.ancestor(at, src, b)?,
            element: Element::Character(src),
        });
    }
    Ok(())
}
fn emit_run(
    out: &mut Output,
    chain: &[Branch],
    anchor: usize,
    at: usize,
    p: usize,
    r: usize,
    b: &mut Budget,
) -> Result<Vec<Branch>> {
    let run = &out.v.source.paragraphs[p].runs[r];
    let member = run.paragraph_placement.get() as usize;
    let mut path = paragraph_path(out.v, chain, anchor, p, member, b)?;
    if run.nested.is_some() {
        path.push(Branch {
            at,
            element: Element::Nested(p, r),
        });
    }
    if let Some(csr) = run.character_range
        && let Some(style) = &run.character_style
    {
        let repeated_nested_style = run.nested.as_ref().is_some_and(|n| n.style == *style);
        character_path(
            out.v,
            &mut path,
            at,
            csr.get() as usize,
            &style.native_id,
            repeated_nested_style,
            b,
        )?;
    }
    out.leaf(at, &path, p, r, b)?;
    Ok(path)
}
#[derive(Copy, Clone)]
struct Context {
    anchor: usize,
    paragraph: bool,
    xml_story: bool,
}
fn emit_math_field(
    out: &mut Output,
    chain: &[Branch],
    action: FieldAction,
    ctx: Context,
    b: &mut Budget,
) -> Result<()> {
    let field = &out.v.source.math_tools_fields[action.index];
    if ctx.xml_story && action.paragraph.is_some() {
        return Ok(());
    }
    let parent = if let Some((p, r)) = action.paragraph
        && ctx.paragraph
    {
        let range = &out.v.source.paragraphs[p].math_tools_ranges[r];
        let mut path = paragraph_path(
            out.v,
            chain,
            ctx.anchor,
            p,
            range.paragraph_placement.get() as usize,
            b,
        )?;
        if let Some(csr) = range.character_placement {
            let at = csr.get() as usize;
            let src = out.v.src(at);
            if let Some(style) = out.v.xml(src).attribute(None, "AppliedCharacterStyle") {
                character_path(out.v, &mut path, at, src, style, false, b)?;
            }
        }
        out.path(&path, Some(p), b)?
    } else {
        out.path(chain, None, b)?
    };
    // The real field participates in sibling grouping and moves with its tagged parent.
    // Keep its physical source (including attribute text) in the immutable compound.
    b.records(1)?;
    out.nodes.push(TaggedNode {
        math_tools_field: Some(safe(action.index)),
        endnote_owner: None,
        note_text_range: None,
        parent: Some(safe(parent)),
        placement: Some(field.field_placement),
        source_node: Some(safe(out.v.src(field.field_placement.get() as usize))),
        origin: TagOrigin::Native,
        name: Some(elements::qname(None, None, "MathToolsML", b)?),
        attributes: BTreeMap::new(),
        namespaces: BTreeMap::new(),
        source_path: None,
        run: None,
    });
    Ok(())
}
fn render(v: &View, paths: bool, b: &mut Budget) -> Result<Vec<TaggedNode>> {
    let root = Branch {
        at: 0,
        element: Element::Root,
    };
    let mut chain = vec![root];
    let lifted = v.lifted_story_breaks(b)?;
    let mut out = Output {
        v,
        nodes: vec![],
        active: vec![],
        paths,
        merged_paths: BTreeSet::new(),
    };
    out.path(&chain, None, b)?;
    enum Visit {
        Enter(usize, Context, bool),
        Field(FieldAction, Context),
        Leave(usize, usize, Option<Vec<Branch>>, usize),
    }
    let initial = Context {
        anchor: 1,
        paragraph: false,
        xml_story: false,
    };
    let mut stack = vec![];
    for xml in [false, true] {
        for (i, p) in v.source.ordered_nodes.iter().enumerate().rev() {
            if p.parent.is_none() && (v.name(i) == "XmlStory") == xml {
                b.indexes(1)?;
                stack.push(Visit::Enter(i, initial, false));
            }
        }
    }
    let mut active = BTreeSet::new();
    while let Some(visit) = stack.pop() {
        let (at, mut ctx, linked) = match visit {
            Visit::Leave(i, size, saved, start) => {
                if v.paragraph_tags.contains(&v.src(i)) && v.layers[i].is_some() {
                    out.repeat_promoted_children(i, start, b)?;
                }
                if let Some(old) = saved {
                    chain = old
                } else {
                    chain.truncate(size);
                }
                active.remove(&i);
                continue;
            }
            Visit::Field(action, ctx) => {
                emit_math_field(&mut out, &chain, action, ctx, b)?;
                continue;
            }
            Visit::Enter(i, c, l) => (i, c, l),
        };
        b.work(1)?;
        if v.skip.contains(&at) && !linked {
            continue;
        }
        if !active.insert(at) {
            return Err(EngineError::new(
                "tag_reference_cycle",
                "tagging",
                "Cyclic XMLContent story placement",
            ));
        }
        let before = chain.len();
        let mut saved = None;
        b.indexes(2)?;
        let src = v.src(at);
        let name = v.name(at);
        if let Some(&story) = v.references.get(&at) {
            b.indexes(1)?;
            stack.push(Visit::Leave(at, before, None, out.nodes.len()));
            if let Some(story) = story {
                stack.push(Visit::Enter(story, ctx, true));
            }
            continue;
        }
        let mut host = None;
        if let Some(actions) = v.actions.get(&at) {
            for &action in actions {
                match action {
                    Action::Run(p, r) if !ctx.xml_story => {
                        let path = emit_run(&mut out, &chain, ctx.anchor, at, p, r, b)?;
                        if v.source.paragraphs[p].runs[r].kind == RunKind::Object {
                            host = Some(path);
                        }
                    }
                    Action::Break(p) if !ctx.xml_story => {
                        let mut path = paragraph_path(
                            v,
                            &chain,
                            ctx.anchor,
                            p,
                            v.source.paragraphs[p]
                                .constituents
                                .last()
                                .unwrap()
                                .placement
                                .get() as usize,
                            b,
                        )?;
                        if v.source.paragraphs[p].runs.is_empty() {
                            out.path(&path, Some(p), b)?;
                        }
                        if lifted.contains(&at) {
                            continue;
                        }
                        path.truncate(ctx.anchor);
                        path.push(Branch {
                            at,
                            element: Element::Separator,
                        });
                        out.path(&path, None, b)?;
                    }
                    _ => (),
                }
            }
        }
        if let Some(path) = host {
            saved = Some(std::mem::replace(&mut chain, path));
        }
        stack.push(Visit::Leave(at, before, saved, out.nodes.len()));
        let mut emit = false;
        match name {
            "XmlStory" | "Story" => {
                ctx.xml_story = name == "XmlStory";
                ctx.paragraph = false;
                ctx.anchor = chain.len();
            }
            "ParagraphStyleRange" => {
                if let Some(&first) = v.tagged_stories.get(&at) {
                    chain.push(Branch {
                        at: first,
                        element: Element::Structure("genDoc"),
                    });
                }
                ctx.anchor = chain.len();
                ctx.paragraph = true;
            }
            "XMLElement" => {
                if !v.discard {
                    if v.paragraph_tags.contains(&src) && v.layers[at].is_some() {
                        chain.push(Branch {
                            at,
                            element: Element::Promoted(src),
                        });
                    }
                    chain.push(Branch {
                        at,
                        element: Element::Embedded(src),
                    });
                    if v.multi_tags.contains(&src) {
                        ctx.anchor = chain.len();
                        emit = true;
                    } else {
                        emit = !ctx.paragraph
                            || v.children[at]
                                .iter()
                                .all(|&c| matches!(v.name(c), "" | "XMLAttribute"));
                    }
                }
            }
            "Group" | "TextFrame" if v.fixed => {
                chain.push(Branch {
                    at,
                    element: Element::Structure("div"),
                });
                emit = true;
            }
            "Group" | "TextFrame" if ctx.paragraph || name == "Group" => {
                chain.push(Branch {
                    at,
                    element: Element::Structure("genFrame"),
                });
                emit = true;
                ctx.paragraph = false;
                ctx.anchor = chain.len();
            }
            "Table" | "Cell" => {
                if name == "Table" || !v.cell_tags.contains(&src) {
                    chain.push(Branch {
                        at,
                        element: Element::Structure(if name == "Table" {
                            "genTable"
                        } else {
                            "genCell"
                        }),
                    });
                    emit = true;
                }
                ctx.paragraph = false;
                ctx.anchor = chain.len();
            }
            "HiddenText" => {
                // Keep the owning element inside its surrounding paragraph.
                // Empty hidden containers disappear during tagged cleanup.
                chain.push(Branch {
                    at,
                    element: Element::Native,
                });
            }
            "Column"
            | "XMLInstruction"
            | "Rectangle"
            | "Polygon"
            | "Oval"
            | "GraphicLine"
            | "Image"
            | "EPS"
            | "PDF"
            | "WMF"
            | "Footnote"
            | "Endnote"
            | "EndnoteRange"
            | "PageReference"
            | "ParagraphDestination"
            | "HyperlinkTextDestination" => {
                if let Some(&tag) = v.backing.get(&src)
                    && v.source.ordered_nodes[at].parent.is_none()
                {
                    chain.push(Branch {
                        at,
                        element: Element::Embedded(tag),
                    });
                }
                if !v.unwrapped_shapes.contains(&at) {
                    chain.push(Branch {
                        at,
                        element: Element::Native,
                    });
                    emit = true;
                }
                ctx.paragraph = false;
                ctx.anchor = chain.len();
            }
            _ => (),
        }
        if emit {
            out.path(&chain, None, b)?;
        }
        if let Some(fields) = v.field_entries.get(&at) {
            for &action in fields {
                emit_math_field(&mut out, &chain, action, ctx, b)?;
            }
        }
        if let Some(fields) = v.field_exits.get(&at) {
            b.indexes(fields.len())?;
            stack.extend(fields.iter().rev().map(|&a| Visit::Field(a, ctx)));
        }
        if !matches!(
            name,
            "Properties" | "XMLAttribute" | "InCopyExportOption" | "StoryPreference"
        ) {
            for &c in v.children[at].iter().rev() {
                b.indexes(1)?;
                stack.push(Visit::Enter(c, ctx, false));
            }
        }
    }
    out.nodes = autocorrect::apply(out.nodes, v, b)?;
    if paths {
        unique_paths(&mut out.nodes, b)?;
    }
    Ok(out.nodes)
}
/// Move each regrouped field to a typed insertion slot in the public tagged tree.
/// The attachment's following sibling is a content node, skipping Properties and other fields.
fn take_math_fields(
    nodes: &mut Vec<TaggedNode>,
    b: &mut Budget,
) -> Result<Vec<TaggedMathToolsField>> {
    b.work(nodes.len())?;
    if !nodes.iter().any(|n| n.math_tools_field.is_some()) {
        return Ok(Vec::new());
    }
    b.indexes(nodes.len().saturating_mul(2))?;
    let mut next_sibling = vec![None; nodes.len()];
    let mut remap = Vec::with_capacity(nodes.len());
    let mut fields = Vec::new();
    for (i, node) in nodes.iter().enumerate().rev() {
        let Some(p) = node.parent else { continue };
        if let Some(field) = node.math_tools_field {
            b.records(1)?;
            fields.push(TaggedMathToolsField {
                field,
                attachment: TaggedAttachment {
                    parent: p,
                    before: next_sibling[p.get() as usize],
                },
            });
        } else if !node
            .name
            .as_ref()
            .is_some_and(|q| q.namespace.is_none() && q.local == "Properties")
        {
            next_sibling[p.get() as usize] = Some(safe(i));
        }
    }
    let mut kept = 0;
    nodes.retain_mut(|n| {
        remap.push(safe(kept));
        if n.math_tools_field.is_some() {
            return false;
        }
        n.parent = n.parent.map(|p| remap[p.get() as usize]);
        kept += 1;
        true
    });
    fields.reverse();
    for f in &mut fields {
        f.attachment.parent = remap[f.attachment.parent.get() as usize];
        f.attachment.before = f.attachment.before.map(|i| remap[i.get() as usize]);
    }
    Ok(fields)
}
fn unique_paths(nodes: &mut [TaggedNode], b: &mut Budget) -> Result<()> {
    let mut counts = BTreeMap::<String, (usize, usize)>::new();
    // AC7 copies its selected child's attributes verbatim in the cleanup pass.
    let copied = |n: &TaggedNode| {
        n.attributes
            .get("{http://transpect.io/idml2xml}reason")
            .is_some_and(|r| r.ends_with(" ac7"))
    };
    for p in nodes
        .iter()
        .filter(|n| !copied(n))
        .filter_map(|n| n.source_path.as_ref())
    {
        b.work(p.len())?;
        if let Some((count, _)) = counts.get_mut(p) {
            *count += 1
        } else {
            b.records(1)?;
            counts.insert(b.string(p)?, (1, 0));
        }
    }
    for path in nodes
        .iter_mut()
        .filter(|n| !copied(n))
        .filter_map(|n| n.source_path.as_mut())
    {
        let (total, index) = counts.get_mut(path).unwrap();
        *index += 1;
        if *total > 1 {
            b.bytes(24)?;
            use std::fmt::Write;
            write!(path, ";n={index}").unwrap();
        }
    }
    Ok(())
}
pub(crate) fn build(
    id: SortedId,
    source: &ResolvedSource,
    compound: &CompoundDocument,
    package: &Package,
    options: CompatibilityOptions,
) -> Result<TaggedDocument> {
    let mut b = Budget::new(&package.metadata.limits);
    if !matches!(
        options.entrypoint.as_str(),
        "P001" | "P002" | "P004" | "P009"
    ) {
        return Err(EngineError::new(
            "invalid_options",
            "tagging",
            "Expected a tagging profile",
        ));
    }
    for (k, v) in &options.overrides {
        if v.is_array() || v.is_object() {
            return Err(EngineError::new(
                "invalid_options",
                "tagging",
                "Expected scalar option",
            ));
        }
        b.records(2)?;
        b.bytes((k.len() + v.as_str().map_or(0, str::len)).saturating_mul(3))?;
    }
    let effective_options =
        EffectiveOptions::resolve(&options.entrypoint, options.overrides.clone())?.value;
    let srcpaths = effective_options
        .values
        .get("srcpaths")
        .or_else(|| source.effective_options.values.get("srcpaths"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let effect = |key: &str, from_sorted: bool, frontend: bool| {
        effective_options
            .values
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(if options.entrypoint == "P009" {
                frontend
            } else {
                from_sorted
            })
    };
    let discard_tagging = effect("discard-tagging", source.effects.discard_tagging, true);
    let fixed_layout = effect("fixed-layout", source.effects.fixed_layout, false);
    if source.effects.discard_tagging && !discard_tagging {
        return Err(EngineError::new(
            "invalid_options",
            "tagging",
            "The sorted stage discarded embedded XML placements",
        ));
    }
    let view = View::new(
        source,
        compound,
        package,
        discard_tagging,
        fixed_layout,
        &mut b,
    )?;
    let mut nodes = render(&view, srcpaths, &mut b)?;
    let math_tools_fields = take_math_fields(&mut nodes, &mut b)?;
    Ok(TaggedDocument {
        sorted: id,
        options,
        effective_options,
        srcpaths,
        discard_tagging,
        fixed_layout,
        nodes,
        math_tools_fields,
    })
}
