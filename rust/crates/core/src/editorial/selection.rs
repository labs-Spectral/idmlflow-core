use super::*;

#[derive(Default, Clone, Copy)]
struct Counts {
    text: usize,
    resources: usize,
    direct_text: bool,
    bom: bool,
}
#[derive(Clone, Copy, Default)]
struct Context {
    excluded: bool,
    structural_exclusion: bool,
    technical: bool,
    metadata: bool,
    content: bool,
    story: bool,
    foreign: bool,
    // The placed scope and physical caption distinguish repeated relocated owners.
    scope: Option<SafeInteger>,
    caption: Option<SafeInteger>,
}
fn visibility(value: Option<&str>) -> Option<bool> {
    match value {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    }
}
fn conditions(ids: &str, index: &BTreeMap<&str, Option<bool>>) -> Option<bool> {
    if ids.is_empty() || ids == "n" {
        return Some(true);
    }
    if let Some(v) = index.get(ids) {
        return *v;
    }
    // Native identifiers can contain spaces. Only the next Condition/ opens a new identity.
    let mut unknown = false;
    for id in ids
        .trim()
        .trim_start_matches("Condition/")
        .split(" Condition/")
    {
        let key = format!("Condition/{}", id.trim_end());
        match index.get(key.as_str()).copied().flatten() {
            Some(true) => return Some(true),
            None => unknown = true,
            _ => (),
        }
    }
    if unknown { None } else { Some(false) }
}
fn graphic(name: &str) -> bool {
    matches!(
        name,
        "Image" | "PDF" | "EPS" | "WMF" | "PICT" | "ImportedPage" | "SVG" | "Graphic"
    )
}
fn known_text_element(name: &str) -> bool {
    matches!(
        name,
        "Caption"
            | "Content"
            | "Br"
            | "TextVariableInstance"
            | "ParagraphStyleRange"
            | "CharacterStyleRange"
            | "HiddenText"
            | "Change"
            | "HyperlinkTextSource"
            | "CrossReferenceSource"
            | "HyperlinkTextDestination"
            | "ParagraphDestination"
            | "HyperlinkURLDestination"
            | "XMLElement"
            | "XMLAttribute"
            | "XMLInstruction"
            | "Footnote"
            | "Endnote"
            | "EndnoteRange"
            | "Table"
            | "Cell"
            | "Row"
            | "Column"
            | "Group"
            | "TextFrame"
            | "Story"
            | "XmlStory"
            | "Oval"
            | "Polygon"
            | "Rectangle"
            | "GraphicLine"
            | "Note"
            | "PageReference"
            | "TextFramePreference"
            | "Properties"
            | "MathToolsML"
            | "MathToolsMathML"
            | "MathToolsMLAlternative"
            | "MathTools"
            | "StoryPreference"
            | "InCopyExportOption"
    )
}
fn list_property(k: &str) -> bool {
    k.starts_with("Numbering")
        || k.starts_with("Bullets")
        || k.starts_with("BulletChar")
        || matches!(
            k,
            "AppliedNumberingList" | "ContinueNumbering" | "RestartNumbering"
        )
}
fn structural_property(k: &str) -> bool {
    list_property(k) || matches!(k, "DropCapStyle" | "DropCapCharacters" | "DropCapLines")
}
struct DropCap {
    style: StyleKey,
    remaining: u64,
}
impl DropCap {
    fn from(
        properties: &BTreeMap<String, String>,
        names: &styles::StyleIndex,
        styles: &[StyleDescription],
    ) -> Option<Self> {
        let lines = properties.get("DropCapLines")?.parse::<u64>().ok()?;
        let remaining = properties.get("DropCapCharacters")?.parse::<u64>().ok()?;
        let native = properties.get("DropCapStyle")?;
        (lines > 1 && remaining > 0 && native != "n" && !native.is_empty()).then(|| Self {
            style: StyleKey {
                category: StyleCategory::Character,
                native_id: match names.resolve(StyleCategory::Character, false, native) {
                    Some(styles::Candidate::Unique(i)) => styles[i].key.native_id.clone(),
                    _ => native.clone(),
                },
            },
            remaining,
        })
    }
}
fn graphic_property(k: &str) -> bool {
    !structural_property(k) && crate::hub::graphical_property(k)
}
struct SelectionIndex<'a> {
    conditions: BTreeMap<&'a str, Option<bool>>,
    effective_layers: Vec<Option<&'a str>>,
    captions: Vec<Option<SafeInteger>>,
    layers: BTreeMap<&'a str, Option<bool>>,
    counts: Vec<Counts>,
    props: BTreeMap<SafeInteger, BTreeMap<String, String>>,
    property_conditions: BTreeMap<SafeInteger, Vec<&'a str>>,
    overrides: BTreeSet<SafeInteger>,
    restart_records: BTreeMap<(&'a str, Locator), BTreeMap<String, String>>,
}
impl<'a> SelectionIndex<'a> {
    fn new(n: &Native<'a>, budget: &mut u64) -> Result<Self> {
        let mut conditions_index = BTreeMap::new();
        let mut layers = BTreeMap::new();
        let mut effective_layers: Vec<Option<&str>> = Vec::with_capacity(n.compound.nodes.len());
        let mut captions = Vec::with_capacity(n.compound.nodes.len());
        let mut counts = vec![Counts::default(); n.compound.nodes.len()];
        let mut props = BTreeMap::<SafeInteger, BTreeMap<String, String>>::new();
        let mut property_conditions = BTreeMap::<SafeInteger, Vec<&str>>::new();
        let mut overrides = BTreeSet::new();
        let mut restart_records = BTreeMap::new();
        for i in 0..n.compound.nodes.len() {
            let node = safe(i);
            let name = n.name(node);
            let caption = if crate::hub::is_caption(name, n.attr(node, "MarkupTag")) {
                Some(node)
            } else {
                n.parent(node).and_then(|p| captions[idx(p)])
            };
            captions.push(caption);
            effective_layers.push(
                n.attr(node, "ItemLayer")
                    .filter(|id| *id != "n")
                    .or_else(|| n.parent(node).and_then(|p| effective_layers[idx(p)])),
            );
            if let Some(id) = n.attr(node, "Self") {
                if name == "Condition" {
                    conditions_index
                        .entry(id)
                        .and_modify(|v| *v = None)
                        .or_insert(visibility(n.attr(node, "Visible")));
                }
                if name == "Layer" {
                    layers.entry(id).and_modify(|v| *v = None).or_insert(
                        n.attr(node, "Visible")
                            .map_or(Some(true), |s| visibility(Some(s))),
                    );
                }
            }
            counts[i].text = if n.parent(node).is_some_and(|p| n.name(p) == "Content") {
                n.data(node).map_or(0, |s| s.chars().count())
            } else {
                n.attr(node, "ResultText").map_or(0, |s| s.chars().count())
            };
            if let Some(parent) = n.parent(node)
                && let Some(data) = n.data(node)
            {
                if !data.trim().is_empty() {
                    counts[idx(parent)].direct_text = true;
                }
                counts[i].bom = n.name(parent) == "Content" && data == "\u{feff}";
            }
            counts[i].resources = usize::from(graphic(name));
            if name == "NumberingRestartPolicies"
                && let Some(parent) = n.parent(node).filter(|p| n.name(*p) == "Properties")
                && let Some(owner) = n.parent(parent)
            {
                let mut record = BTreeMap::new();
                for (attr, key) in [
                    ("RestartPolicy", "NumberingRestartPolicy"),
                    ("LowerLevel", "NumberingRestartLowerLevel"),
                    ("UpperLevel", "NumberingRestartUpperLevel"),
                ] {
                    if let Some(value) = n.attr(node, attr) {
                        crate::xml::charge(
                            budget,
                            ((value.len() + key.len() + 64) * 2) as u64,
                            "Editorial numbering restart record",
                        )?;
                        record.insert(key.to_owned(), value.to_owned());
                    }
                }
                if n.name(owner) == "ParagraphStyleRange" {
                    // An explicit, empty local record also supersedes an inherited policy.
                    record.entry("NumberingRestartPolicy".into()).or_default();
                    props.entry(owner).or_default().extend(record);
                } else if n.name(owner) == "ParagraphStyle" {
                    let (part, xml) = n.compound.source(n.package, idx(node));
                    restart_records.insert((part, xml.locator), record);
                }
            }
            if matches!(name, "ParagraphStyleRange" | "CharacterStyleRange") {
                for a in n
                    .node(node)
                    .attributes()
                    .iter()
                    .filter(|a| a.name.namespace.is_none())
                {
                    if structural_property(&a.name.local) {
                        crate::xml::charge(
                            budget,
                            (a.name.local.len() + a.value.len() + 64) as u64,
                            "Native structural property index",
                        )?;
                        props
                            .entry(node)
                            .or_default()
                            .insert(a.name.local.clone(), a.value.clone());
                    }
                    if graphic_property(&a.name.local) {
                        overrides.insert(node);
                    }
                }
            }
            if let Some(prop) = n.parent(node)
                && let Some(container) = n.parent(prop)
            {
                if n.name(container) == "Properties"
                    && let Some(owner) = n.parent(container)
                {
                    if structural_property(n.name(prop))
                        && let Some(value) = n.data(node)
                    {
                        crate::xml::charge(
                            budget,
                            (value.len() + n.name(prop).len() + 64) as u64,
                            "Native structural property index",
                        )?;
                        props
                            .entry(owner)
                            .or_default()
                            .entry(n.name(prop).into())
                            .or_default()
                            .push_str(value);
                    }
                    if graphic_property(n.name(prop)) {
                        overrides.insert(owner);
                    }
                }
                if n.name(prop) == "ListItem"
                    && n.name(container) == "AppliedConditions"
                    && let Some(owner) = n.parent(container).and_then(|v| n.parent(v))
                    && let Some(value) = n.data(node)
                {
                    property_conditions.entry(owner).or_default().push(value);
                }
            }
        }

        for i in (0..counts.len()).rev() {
            if let Some(parent) = n.parent(safe(i)) {
                let val = counts[i];
                counts[idx(parent)].text += val.text;
                counts[idx(parent)].resources += val.resources;
                counts[idx(parent)].bom |= val.bom;
            }
        }
        Ok(Self {
            conditions: conditions_index,
            effective_layers,
            captions,
            layers,
            counts,
            props,
            property_conditions,
            overrides,
            restart_records,
        })
    }
    fn structural_properties(
        &self,
        node: SafeInteger,
        style: Option<&StyleDescription>,
        budget: &mut u64,
    ) -> Result<BTreeMap<String, String>> {
        let mut list = BTreeMap::new();
        if let Some(desc) = style {
            for prop in &desc.effective_properties {
                crate::xml::charge(budget, 1, "Editorial style cascade work")?;
                if prop.name.namespace.is_none() && structural_property(&prop.name.local) {
                    crate::xml::charge(
                        budget,
                        (prop.name.local.len() + prop.value.len() + 64) as u64,
                        "Editorial structural properties",
                    )?;
                    list.insert(prop.name.local.clone(), prop.value.clone());
                    if prop.name.local == "NumberingRestartPolicies"
                        && let Some(record) = self
                            .restart_records
                            .get(&(prop.source.part.as_str(), prop.source.locator))
                    {
                        let bytes = size(record, *budget)?;
                        *budget -= bytes;
                        list.extend(record.clone());
                    }
                }
            }
        }
        if let Some(local) = self.props.get(&node) {
            let bytes = size(local, *budget)?;
            *budget -= bytes;
            if local.contains_key("NumberingRestartPolicy") {
                for name in [
                    "NumberingRestartPolicy",
                    "NumberingRestartLowerLevel",
                    "NumberingRestartUpperLevel",
                ] {
                    list.remove(name);
                }
            }
            list.extend(local.clone());
        }
        Ok(list)
    }
    fn visible(&self, n: &Native, node: SafeInteger) -> Option<bool> {
        if let Some(ids) = n.attr(node, "AppliedConditions") {
            conditions(ids, &self.conditions)
        } else if let Some(ids) = self.property_conditions.get(&node) {
            let mut unknown = false;
            if ids.iter().any(|id| match conditions(id, &self.conditions) {
                None => {
                    unknown = true;
                    false
                }
                Some(v) => v,
            }) {
                Some(true)
            } else if unknown {
                None
            } else {
                Some(false)
            }
        } else {
            Some(true)
        }
    }
    fn record(
        &self,
        n: &Native,
        events: &mut Vec<EditorialEvent>,
        why: &'static str,
        node: SafeInteger,
        at: Option<SafeInteger>,
        budget: &mut u64,
    ) -> Result<()> {
        let counts = self.counts[idx(node)];
        events.push(event(
            why,
            n.source(node, budget)?,
            at,
            counts.text,
            counts.resources,
        ));
        Ok(())
    }
}
/// Only frames in a reached story chain supply visibility. A disconnected frame on an
/// unplaced master can refer to the same physical story without placing any of its text.
fn relevant_layers(
    index: &SelectionIndex,
    r: &ResolvedSource,
    reached: &BTreeSet<SafeInteger>,
) -> BTreeMap<SafeInteger, (bool, bool, bool)> {
    let frames: BTreeMap<_, _> = r.frames.iter().map(|f| (f.node, f)).collect();
    let mut active: Vec<_> = r
        .frames
        .iter()
        .filter(|f| reached.contains(&f.node))
        .collect();
    let seeded: BTreeSet<_> = active.iter().filter_map(|f| f.story).collect();
    // Endnote stories may be reached from a call rather than a placed origin frame.
    active.extend(r.frames.iter().filter(|f| {
        f.story
            .is_some_and(|s| reached.contains(&s) && !seeded.contains(&s))
    }));
    let mut visited = BTreeSet::new();
    let mut states = BTreeMap::<_, (bool, bool, bool)>::new();
    while let Some(frame) = active.pop() {
        let Some(story) = frame.story else { continue };
        if !visited.insert(frame.node) {
            continue;
        }
        let state = states.entry(story).or_default();
        let layer = index.effective_layers[idx(frame.node)];
        match layer.map_or(Some(true), |id| index.layers.get(id).copied().flatten()) {
            Some(true) => state.0 = true,
            Some(false) => state.1 = true,
            None => state.2 = true,
        }
        active.extend(
            [frame.previous, frame.next]
                .into_iter()
                .flatten()
                .filter_map(|id| frames.get(&id).copied())
                .filter(|f| f.story == Some(story)),
        );
    }
    states
}
fn select_placements(
    n: &Native,
    index: &SelectionIndex,
    r: &ResolvedSource,
    profile: &EditorialProfile,
    events: &mut Vec<EditorialEvent>,
    diagnostics: &mut Vec<Diagnostic>,
    budget: &mut u64,
) -> Result<(Vec<Context>, Vec<SafeInteger>)> {
    let reached: BTreeSet<_> = r.ordered_nodes.iter().map(|v| v.node).collect();
    let story_layers = relevant_layers(index, r, &reached);
    let relocated: BTreeSet<_> = r
        .relations
        .iter()
        .filter(|rel| matches!(rel.kind, RelationKind::StoryRef | RelationKind::FigureRef))
        .filter_map(|rel| rel.target)
        .collect();
    let pagination: BTreeSet<_> = r
        .relations
        .iter()
        .filter(|rel| rel.kind == RelationKind::PaginationNote)
        .map(|rel| rel.source)
        .collect();
    let frame_stories: BTreeMap<_, _> = r
        .frames
        .iter()
        .filter_map(|f| Some((f.node, f.story?)))
        .collect();
    for obj in &r.workspace.objects {
        if !obj.on_workspace && !reached.contains(&obj.node) {
            let story = frame_stories.get(&obj.node).copied();
            let affected = story
                .filter(|s| !reached.contains(s))
                .map_or(index.counts[idx(obj.node)], |s| index.counts[idx(s)]);
            reserve_source(budget, &obj.source.part, obj.source.native_id.as_deref())?;
            events.push(event(
                "off-workspace",
                obj.source.clone(),
                None,
                affected.text,
                affected.resources,
            ));
        }
    }
    for i in 0..n.compound.nodes.len() {
        let node = safe(i);
        let why = match n.name(node) {
            "Story" | "XmlStory" if !reached.contains(&node) => "unreached-story",
            "MasterSpread" if !reached.contains(&node) => "non-root-master",
            "Change" if n.attr(node, "ChangeType") == Some("DeletedText") => "deleted-text",
            "Note" if pagination.contains(&node) => "pagination-note",
            "Note" if !reached.contains(&node) => "revision-note",
            "XMLElement" | "XMLAttribute" | "XMLInstruction" if r.effects.discard_tagging => {
                events.push(event(
                    "discarded-source-tagging",
                    n.source(node, budget)?,
                    None,
                    0,
                    0,
                ));
                continue;
            }
            _ => continue,
        };
        index.record(n, events, why, node, None, budget)?;
    }
    let mut contexts: Vec<Context> = Vec::with_capacity(r.ordered_nodes.len());
    let mut selected = vec![];
    for (i, v) in r.ordered_nodes.iter().enumerate() {
        let mut ctx = v.parent.map_or(Context::default(), |p| contexts[idx(p)]);
        let node = v.node;
        let name = n.name(node);
        let position = Some(safe(i));
        let moved = relocated.contains(&node)
            && v.parent.map(|v| r.ordered_nodes[idx(v)].node) != n.parent(node);
        if moved {
            // A StoryRef/FigureRef marker may be native hidden text. The relocated object
            // keeps its own layer/condition, and the importing story still owns its selection.
            ctx = Context {
                excluded: ctx.structural_exclusion,
                structural_exclusion: ctx.structural_exclusion,
                ..Default::default()
            };
        }
        if matches!(
            name,
            "Story" | "XmlStory" | "Footnote" | "EndnoteRange" | "Cell"
        ) {
            ctx.scope = position;
            ctx.story = true;
        }

        if name == "Properties" {
            ctx.metadata = true;
        }
        if let Some(caption) = index.captions[idx(node)] {
            if ctx.caption != Some(caption) {
                ctx.scope = v.parent.or(position);
                ctx.caption = Some(caption);
            }
            ctx.story = true;
        }
        if name == "Content" {
            ctx.content = true;
        }
        let uri = n
            .node(node)
            .element_name()
            .and_then(|q| q.namespace.as_deref());
        if uri == Some("http://www.w3.org/1998/Math/MathML") || name.starts_with("MathTools") {
            ctx.technical = true;
        }
        if !ctx.excluded {
            let (mut reason, mut problem) = (None, None);
            if matches!(name, "Story" | "XmlStory") {
                match story_layers.get(&node).copied() {
                    Some((_, _, true)) => {
                        problem = Some((
                            "unknown-layer-visibility",
                            "Cannot resolve every frame layer",
                        ))
                    }
                    Some((true, true, false)) if profile.include_mixed_layer_stories => index
                        .record(
                            n,
                            events,
                            "included-mixed-layer-story",
                            node,
                            position,
                            budget,
                        )?,
                    Some((true, true, false)) => reason = Some("mixed-layer-visibility"),
                    Some((false, true, false)) => reason = Some("hidden-layer"),
                    _ => (),
                }
            } else if !matches!(name, "TextFrame" | "EndnoteTextFrame")
                && let Some(id) = if moved {
                    index.effective_layers[idx(node)]
                } else {
                    n.attr(node, "ItemLayer").filter(|id| *id != "n")
                }
            {
                match index.layers.get(id).copied().flatten() {
                    Some(false) => reason = Some("hidden-layer"),
                    None => {
                        problem = Some(("unknown-layer-visibility", "Cannot resolve object layer"))
                    }
                    _ => (),
                }
            }
            if name == "XmlStory"
                && index.counts[idx(node)].text == 1
                && index.counts[idx(node)].bom
            {
                reason = Some("control-only-xml-story");
            }
            // The shared resolver unwraps original XML tags and inserted-change wrappers.
            // Their native visibility still applies at the first surviving child.
            let placed_parent = v.parent.map(|p| r.ordered_nodes[idx(p)].node);
            let mut physical = n.parent(node);
            while let Some(owner) = physical.filter(|p| {
                Some(*p) != placed_parent && matches!(n.name(*p), "XMLElement" | "Change")
            }) {
                match index.visible(n, owner) {
                    Some(false) => {
                        reason = Some("hidden-condition");
                        break;
                    }
                    None => {
                        problem = Some((
                            "unknown-condition-visibility",
                            "Unwrapped source ancestor has unresolved conditions",
                        ));
                    }
                    Some(true) => (),
                }
                physical = n.parent(owner);
            }
            if name == "Note" {
                reason = Some("revision-note");
            }
            if name == "HiddenText" {
                reason = Some("native-hidden-text");
            }
            if reason.is_none() {
                let visible = index.visible(n, node);
                match visible {
                    Some(false) => reason = Some("hidden-condition"),
                    None => {
                        problem = Some((
                            "unknown-condition-visibility",
                            "No visible condition and unresolved condition reference",
                        ))
                    }
                    _ => (),
                }
            }
            if let Some(why) = reason {
                if !pagination.contains(&node) {
                    index.record(n, events, why, node, position, budget)?;
                }
                ctx.excluded = true;
                ctx.structural_exclusion |=
                    matches!(name, "Story" | "XmlStory") || why == "hidden-layer";
            } else if let Some((code, why)) = problem {
                diagnostics.push(
                    at(code, why, &n.source(node, budget)?)
                        .diagnostic()
                        .unwrap()
                        .clone(),
                );
            }
        }
        if !ctx.excluded {
            selected.push(safe(i));
            if index.overrides.contains(&node)
                && matches!(name, "ParagraphStyleRange" | "CharacterStyleRange")
            {
                events.push(event(
                    "ignored-graphical-override",
                    n.source(node, budget)?,
                    position,
                    0,
                    0,
                ));
            }
            if ctx.story
                && !ctx.metadata
                && !ctx.technical
                && !ctx.foreign
                && n.node(node).element_name().is_some()
                && (uri.is_some()
                    || (index.counts[idx(node)].text > 0 || index.counts[idx(node)].direct_text)
                        && !known_text_element(name)
                        && !graphic(name))
            {
                ctx.foreign = true;
                diagnostics.push(
                    at(
                        "unprojected-content",
                        "Source element has no qualified editorial construction",
                        &n.source(node, budget)?,
                    )
                    .diagnostic()
                    .unwrap()
                    .clone(),
                );
            }
        }
        contexts.push(ctx);
    }
    Ok((contexts, selected))
}

struct ParagraphSelection {
    excluded_numbering: Vec<ExcludedNumbering>,
    paragraphs: Vec<EditorialParagraph>,
    used: BTreeSet<StyleKey>,
}
fn select_paragraphs(
    n: &Native,
    index: &SelectionIndex,
    r: &ResolvedSource,
    styles: &[StyleDescription],
    contexts: &[Context],
    selected: &[SafeInteger],
    events: &mut Vec<EditorialEvent>,
    budget: &mut u64,
) -> Result<ParagraphSelection> {
    let mut paragraphs = vec![];
    let mut excluded_numbering = vec![];
    let mut used = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let styles_by_key: BTreeMap<_, _> = styles.iter().map(|s| (&s.key, s)).collect();
    let mut names = styles::StyleIndex::default();
    for (i, style) in styles
        .iter()
        .enumerate()
        .filter(|(_, s)| s.key.category == StyleCategory::Character)
    {
        crate::xml::charge(
            budget,
            ((style.key.native_id.len() + style.name.len()) as u64).saturating_mul(4) + 160,
            "Editorial character style index",
        )?;
        names.register(style.key.category, &style.key.native_id, &style.name, i);
    }
    for (pi, para) in r.paragraphs.iter().enumerate() {
        let members: BTreeMap<_, _> = para
            .constituents
            .iter()
            .map(|member| (member.placement, member))
            .collect();
        // A placed paragraph range is only a donor when selected content belongs to it.
        // The native end-break belongs to the last constituent added by Paragraphs::end.
        let mut donors = BTreeSet::new();
        for run in &para.runs {
            if !contexts[idx(run.placement)].excluded
                && (run.kind != RunKind::Text || run.text.chars().any(|c| c != '\u{feff}'))
            {
                donors.insert(run.paragraph_placement);
            }
        }
        for field in &para.math_tools_ranges {
            if !contexts[idx(r.math_tools_fields[idx(field.field)].field_placement)].excluded {
                donors.insert(field.paragraph_placement);
            }
        }
        if para
            .end_break
            .as_ref()
            .is_some_and(|end| !contexts[idx(end.placement)].excluded)
            && let Some(last) = para.constituents.last()
        {
            donors.insert(last.placement);
        }
        if donors.is_empty() {
            for member in &para.constituents {
                let style = member
                    .style
                    .as_ref()
                    .or(para.style.as_ref())
                    .and_then(|k| styles_by_key.get(k).copied());
                let mut properties =
                    index.structural_properties(member.source_node, style, budget)?;
                if properties
                    .get("BulletsAndNumberingListType")
                    .is_some_and(|v| v == "NumberedList")
                {
                    crate::xml::charge(budget, 128, "Excluded native numbering occurrence")?;
                    excluded_numbering.push(ExcludedNumbering {
                        resolved_paragraph: safe(pi),
                        container: ListContainer {
                            placement: para.scope,
                            caption_node: contexts[idx(member.placement)].caption,
                        },
                        family: properties.remove("AppliedNumberingList"),
                        level: lists::level(&properties),
                    });
                }
            }
        }
        let retained_styles: BTreeSet<_> = para
            .constituents
            .iter()
            .filter(|m| donors.contains(&m.placement) && !contexts[idx(m.placement)].excluded)
            .filter_map(|m| m.style.as_ref())
            .filter(|s| styles::has_binding(&s.native_id))
            .collect();
        let fallback = retained_styles
            .first()
            .copied()
            .filter(|_| retained_styles.len() == 1);
        // A shared nested instruction inherited solely from a discarded named donor
        // stays in ResolvedSource, without styling the surviving neutral sibling.
        let nested_style_retained = para
            .style
            .as_ref()
            .is_none_or(|k| retained_styles.contains(k));
        let mut groups = Vec::<EditorialParagraph>::new();
        let mut caps = vec![];
        // Consolidated siblings with different named styles keep their source membership.
        for member in &para.constituents {
            if contexts[idx(member.placement)].excluded {
                continue;
            }
            let style = member
                .style
                .as_ref()
                .filter(|key| styles::has_binding(&key.native_id))
                .or(fallback);

            let mut list = index.structural_properties(
                member.source_node,
                style.and_then(|k| styles_by_key.get(k).copied()),
                budget,
            )?;
            let cap = DropCap::from(&list, &names, styles);
            list.retain(|k, _| list_property(k));
            if let Some(g) = groups
                .last_mut()
                .filter(|g| g.style.as_ref() == style && g.list_properties == list)
            {
                g.constituents.push(member.placement);
                continue;
            }
            caps.push(cap);
            groups.push(EditorialParagraph {
                resolved_paragraph: Some(safe(pi)),
                source: n.source(member.source_node, budget)?,
                placement: member.placement,
                constituents: vec![member.placement],
                caption_node: contexts[idx(member.placement)].caption,
                source_break: None,
                style: style.cloned(),
                runs: vec![],
                end_break: false,
                math_fields: vec![],
                list_properties: list,
            });
        }
        for (ri, run) in para.runs.iter().enumerate() {
            covered.insert(run.placement);
            if contexts[idx(run.paragraph_placement)].excluded
                || contexts[idx(run.placement)].excluded
            {
                continue;
            }
            let gi = groups
                .partition_point(|g| g.placement <= run.paragraph_placement)
                .saturating_sub(1);
            let Some(group) = groups.get_mut(gi) else {
                continue;
            };
            let mut spans = Vec::with_capacity(2);
            let length = run.text.chars().count();
            let mut prefix = 0;
            if let Some(cap) = &mut caps[gi]
                && cap.remaining > 0
                && length > 0
            {
                prefix = cap.remaining.min(length as u64) as usize;
                cap.remaining -= prefix as u64;
                spans.push((0, prefix, Some(&cap.style)));
            }
            if prefix < length || length == 0 {
                spans.push((prefix, length, None));
            }
            let split = run
                .text
                .char_indices()
                .nth(prefix)
                .map_or(run.text.len(), |(i, _)| i);
            for (from, to, cap) in spans {
                let mut styles = vec![];
                for style in [
                    run.character_style.as_ref(),
                    run.nested
                        .as_ref()
                        .filter(|_| nested_style_retained)
                        .map(|v| &v.style),
                    cap,
                ]
                .into_iter()
                .flatten()
                {
                    if crate::styles::has_binding(&style.native_id) && !styles.contains(style) {
                        crate::xml::charge(
                            budget,
                            (style.native_id.len() + 32) as u64,
                            "Editorial style occurrences",
                        )?;
                        styles.push(style.clone());
                    }
                }
                let value = if cap.is_some() {
                    &run.text[..split]
                } else {
                    &run.text[split..]
                };
                crate::xml::charge(
                    budget,
                    (value.len().saturating_mul(8) + 256) as u64,
                    "Editorial text and character provenance",
                )?;
                let offsets = run.range.map(|r| DecodedRange {
                    start: safe(idx(r.start) + from),
                    end: safe(idx(r.start) + to),
                    unit: r.unit,
                });
                let mut selected_run = EditorialRun {
                    source: n.source(run.source_node, budget)?,
                    placement: run.placement,
                    source_node: run.source_node,
                    kind: run.kind,
                    text: value.into(),
                    range: offsets,
                    styles,
                    resolved_run: Some(safe(ri)),
                    technical_text: contexts[idx(run.placement)].technical,
                    removed_feff: vec![],
                };
                text::select(&mut selected_run, events, budget)?;
                if !selected_run.text.is_empty() {
                    used.extend(selected_run.styles.iter().cloned());
                }
                group.runs.push(selected_run);
            }
        }
        if let Some(end) = &para.end_break {
            covered.insert(end.placement);
            if !contexts[idx(end.placement)].excluded
                && let Some(last) = groups.last_mut()
            {
                last.end_break = true;
                last.source_break = Some(*end);
            }
        }
        for field in &para.math_tools_ranges {
            let f = &r.math_tools_fields[idx(field.field)];
            if !contexts[idx(f.field_placement)].excluded
                && members.contains_key(&field.paragraph_placement)
            {
                let gi = groups
                    .partition_point(|g| g.placement <= field.paragraph_placement)
                    .saturating_sub(1);
                if let Some(group) = groups.get_mut(gi) {
                    group.math_fields.push(field.field);
                }
            }
        }
        for g in groups {
            if g.end_break
                || !g.math_fields.is_empty()
                || g.runs
                    .iter()
                    .any(|run| !run.text.is_empty() || run.kind != RunKind::Text)
            {
                used.extend(g.style.clone());
                paragraphs.push(g);
            }
        }
    }
    // Walk selected occurrences in native order. A styled run ends a bare group in
    // the same scope. Notes, cells and relocated captions each have their own group.
    let mut open = BTreeMap::new();
    for &position in selected {
        let ctx = contexts[idx(position)];
        let scope = (ctx.scope, ctx.caption);
        if covered.contains(&position) {
            open.remove(&scope);
            continue;
        }
        let node = r.ordered_nodes[idx(position)].node;
        if !ctx.story || ctx.metadata || ctx.technical {
            continue;
        }
        let name = n.name(node);
        let value = n.data(node).filter(|v| {
            (ctx.content || ctx.foreign) && (!ctx.foreign || ctx.content || !v.trim().is_empty())
        });
        let mut emit =
            |kind: Option<RunKind>, value: &str, range: Option<DecodedRange>| -> Result<()> {
                crate::xml::charge(
                    budget,
                    (value.len().saturating_mul(8) + 256) as u64,
                    "Unstyled source text and provenance",
                )?;
                let i = match open.entry(scope) {
                    std::collections::btree_map::Entry::Occupied(e) => *e.get(),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        paragraphs.push(EditorialParagraph {
                            resolved_paragraph: None,
                            source: n.source(node, budget)?,
                            placement: position,
                            constituents: vec![],
                            caption_node: ctx.caption,
                            style: None,
                            runs: vec![],
                            end_break: false,
                            source_break: None,
                            math_fields: vec![],
                            list_properties: BTreeMap::new(),
                        });
                        *e.insert(paragraphs.len() - 1)
                    }
                };
                if let Some(kind) = kind {
                    let mut run = EditorialRun {
                        source: n.source(node, budget)?,
                        placement: position,
                        source_node: node,
                        kind,
                        text: value.into(),
                        range,
                        styles: vec![],
                        resolved_run: None,
                        technical_text: false,
                        removed_feff: vec![],
                    };
                    text::select(&mut run, events, budget)?;
                    if !run.text.is_empty() || kind == RunKind::VariableResult {
                        paragraphs[i].runs.push(run);
                    }
                } else {
                    paragraphs[i].end_break = true;
                    paragraphs[i].source_break = Some(ParagraphBreak {
                        placement: position,
                        range,
                    });
                    open.remove(&scope);
                }
                Ok(())
            };
        match name {
            "Br" => emit(None, "", None)?,
            "TextVariableInstance" => {
                if let Some((value, range)) = crate::resolve::recorded_variable(n.node(node)) {
                    emit(Some(RunKind::VariableResult), value, Some(range))?;
                }
            }
            _ if ctx.content => {
                if let Some(value) = value {
                    crate::resolve::content_segments(value, |kind, text, range| {
                        emit(kind, text, Some(range))
                    })?;
                }
            }
            _ => {
                if let Some(literal) = value {
                    emit(
                        Some(RunKind::Text),
                        literal,
                        Some(crate::resolve::literal_range(literal)),
                    )?;
                }
            }
        }
    }
    paragraphs.retain(|p| !p.runs.is_empty() || p.end_break || !p.math_fields.is_empty());
    paragraphs.sort_by_key(|p| {
        let field = p
            .math_fields
            .first()
            .map(|i| r.math_tools_fields[idx(*i)].insertion_boundary);
        p.runs
            .first()
            .map(|run| run.placement)
            .into_iter()
            .chain(field)
            .min()
            .or_else(|| p.resolved_paragraph.map(|i| r.paragraphs[idx(i)].placement))
            .unwrap_or(p.placement)
    });
    Ok(ParagraphSelection {
        paragraphs,
        used,
        excluded_numbering,
    })
}
pub(crate) fn select(
    c: &CompoundDocument,
    p: &Package,
    r: ResolvedSource,
    profile: EditorialProfile,
    styles: Vec<StyleDescription>,
    mut budget: u64,
) -> Result<EditorialDocument> {
    let n = Native {
        compound: c,
        package: p,
    };
    for node in (0..c.nodes.len())
        .map(safe)
        .chain(r.ordered_nodes.iter().map(|v| v.node))
    {
        let (part, xml) = c.source(p, idx(node));
        let bytes = 128usize
            .saturating_add(part.len())
            .saturating_add(xml.attribute(None, "Self").map_or(0, str::len));
        crate::xml::charge(
            &mut budget,
            bytes as u64,
            "Editorial selection indexes and source identities",
        )?;
    }
    let index = SelectionIndex::new(&n, &mut budget)?;
    let mut events = Vec::new();
    let diagnostic_bytes = size(&r.diagnostics, budget)?;
    budget -= diagnostic_bytes;
    let mut diagnostics = r.diagnostics.clone();
    let (contexts, selected) = select_placements(
        &n,
        &index,
        &r,
        &profile,
        &mut events,
        &mut diagnostics,
        &mut budget,
    )?;
    let ParagraphSelection {
        paragraphs,
        used,
        excluded_numbering,
    } = select_paragraphs(
        &n,
        &index,
        &r,
        &styles,
        &contexts,
        &selected,
        &mut events,
        &mut budget,
    )?;
    diagnostics.extend(summaries(&events));
    let media = crate::hub::editorial_media(c, p, &r, &selected, budget)?;
    Ok(EditorialDocument {
        text_defaults: EditorialTextDefaults {
            typography: false,
            thin_spaces: false,
            normalize_office_typography_ast: false,
            preserve_logical_breaks: true,
        },
        profile,
        resolved: r,
        styles,
        media,
        used_styles: used.into_iter().collect(),
        excluded_numbering,
        paragraphs,
        selected_placements: selected,
        events,
        diagnostics,
    })
}
