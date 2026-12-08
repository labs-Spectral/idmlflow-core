use super::*;
use crate::styles::{Candidate, StyleIndex};
use properties::{Input, apply};

fn category(k: &str) -> Option<(StyleCategory, &'static str)> {
    use StyleCategory::*;
    match k {
        "ParagraphStyle" => Some((Paragraph, "para")),
        "CharacterStyle" => Some((Character, "inline")),
        "TableStyle" => Some((Table, "table")),
        "CellStyle" => Some((Cell, "cell")),
        "ObjectStyle" => Some((Object, "object")),
        _ => None,
    }
}

pub(super) fn build(
    ctx: &Context<'_>,
    tagged: &TaggedDocument,
    compound: &CompoundDocument,
    all: bool,
    b: &mut Budget,
) -> Result<Vec<HubRule>> {
    let s = &ctx.source;
    let mut index = StyleIndex::default();
    let mut styles = vec![];

    let mut used = BTreeSet::new();
    let mut marker_styles = BTreeSet::new();

    for n in &tagged.nodes {
        for (k, v) in &n.attributes {
            b.charge(k.len() + v.len() + 64)?;
            let kind = match tagged_name(k).as_str() {
                "aid:pstyle" => "ParagraphStyle",
                "aid:cstyle" => "CharacterStyle",
                "aid5:tablestyle" => "TableStyle",
                "aid5:cellstyle" => "CellStyle",
                "idml2xml:objectstyle" => "ObjectStyle",
                _ => continue,
            };
            used.insert((kind, crate::names::style_name(v).0));
        }
    }
    for i in 0..s.xml.len() {
        b.charge(16)?;
        let kind = s.name(i);

        let Some((cat, _)) = category(kind) else {
            continue;
        };
        let Some(id) = s.attr(i, "Self") else {
            continue;
        };
        let n = s.attr(i, "Name").unwrap_or(id);
        b.charge(256 + (n.len() + id.len()).saturating_mul(8))?;
        index.register(cat, id, n, i);
        styles.push(i);
        if kind == "TableStyle" {
            for (k, test) in [
                ("BodyRegionCellStyle", None),
                (
                    "HeaderRegionCellStyle",
                    Some("HeaderRegionSameAsBodyRegion"),
                ),
                (
                    "FooterRegionCellStyle",
                    Some("FooterRegionSameAsBodyRegion"),
                ),
            ] {
                if test.is_some_and(|k| s.attr(i, k) == Some("true")) {
                    continue;
                }
                if let Some(v) = s.attr(i, k) {
                    b.charge(v.len() + 64)?;
                    used.insert(("CellStyle", crate::names::style_name(v).0));
                }
            }
        }
        if kind == "ParagraphStyle" && !ctx.legacy {
            for p in s.properties(i) {
                if s.name(p) == "NumberingCharacterStyle" {
                    let v = s.text(p, b)?;
                    b.charge(64)?;
                    marker_styles.insert(v);
                }
            }
        }
    }
    let mut result = vec![];
    for i in styles {
        let kind = s.name(i);
        let id = s.attr(i, "Self").unwrap();
        let native = s.attr(i, "Name").unwrap_or(id);
        let (cat, layout) = category(kind).unwrap();
        let selected = if all && !ctx.legacy {
            s.style_resource[i] && !(cat == StyleCategory::Object && native == "$ID/[None]")
        } else {
            !(ctx.legacy && cat == StyleCategory::Object)
                && (used.contains(&(kind, crate::names::style_name(id).0))
                    || (cat == StyleCategory::Character
                        && native != "$ID/[No character style]"
                        && marker_styles.contains(id)))
        };
        if !selected {
            continue;
        }
        b.charge(400 + (native.len() + id.len()).saturating_mul(5))?;
        let mut out = HubProperties::default();
        let mut lineage = vec![];
        let mut seen = BTreeSet::new();
        let mut at = i;
        loop {
            b.charge(80 + s.end[at] - at)?;
            if !seen.insert(at) {
                return Err(EngineError::new(
                    "style_inheritance_cycle",
                    "hub",
                    "Cyclic Hub style inheritance",
                ));
            }
            lineage.push(at);
            let Some(base) = s.properties(at).find(|&p| s.name(p) == "BasedOn") else {
                if cat == StyleCategory::Paragraph
                    && let Some(d) = s.default_node
                {
                    for attr in s.xml[d].attributes() {
                        if matches!(
                            attr.name.local.as_str(),
                            "NumberingContinue" | "NumberingApplyRestartPolicy"
                        ) {
                            apply(
                                ctx,
                                Input {
                                    key: &attr.name.local,
                                    value: &attr.value,
                                    source: Some(d),
                                    owner: "TextDefault",
                                    owner_node: Some(d),
                                    element: false,
                                },
                                &mut out,
                                b,
                            )?;
                        }
                    }
                }
                break;
            };
            let reference = s.text(base, b)?;
            if Some(reference.as_str()) == s.attr(at, "Self") {
                break;
            }
            let by_name = match s.attr(base, "type") {
                Some("object") => false,
                Some("string") => true,
                _ => break,
            };
            match index.resolve(cat, by_name, &reference) {
                Some(Candidate::Unique(p)) => at = p,
                Some(Candidate::Ambiguous) => return Err(invalid("Ambiguous Hub style base")),
                _ => break,
            }
        }
        for at in lineage.into_iter().rev() {
            let mut emitted = properties::EmittedAttributes::default();
            for a in s.xml[at].attributes() {
                properties::emit(
                    ctx,
                    Input {
                        key: &name(a.name.namespace.as_deref(), &a.name.local),
                        value: &a.value,
                        owner: kind,
                        source: Some(at),
                        owner_node: Some(at),
                        element: false,
                    },
                    &mut out,
                    &mut emitted,
                    b,
                )?;
            }
            for p in s.properties(at) {
                let key = s.name(p);
                if key == "BasedOn" {
                    continue;
                }
                let v = s.text(p, b)?;
                if key == "SameParaStyleSpacing" && v == "SetIgnore" {
                    continue;
                }
                properties::emit(
                    ctx,
                    Input {
                        key,
                        value: &v,
                        owner: kind,
                        source: Some(p),
                        owner_node: Some(at),
                        element: true,
                    },
                    &mut out,
                    &mut emitted,
                    b,
                )?;
            }
            emitted.overlay_style(&mut out.attributes, b)?;
        }
        if !out.wrappers.is_empty() {
            out.attributes
                .insert("remap".into(), out.wrappers.join(" "));
            out.wrappers.clear();
        }
        properties::finish(&mut out, &Attrs::new(), ctx, b)?;
        let mut group_path = vec![];
        let mut parent = compound.nodes[i].parent;
        while let Some(index) = parent.map(|id| id.get() as usize) {
            if !crate::styles::is_style_group(s.name(index)) {
                break;
            }
            if let Some(name) = s.attr(index, "Name") {
                b.charge(32 + name.len())?;
                group_path.push(name.to_owned());
            }
            parent = compound.nodes[index].parent;
        }
        group_path.reverse();
        result.push(HubRule {
            key: Some(StyleKey {
                category: cat,
                native_id: id.into(),
            }),
            source_node: Some(safe(i)),
            native_name: native.into(),
            group_path,
            name: crate::names::hub_slug(&crate::names::style_name(native).0),
            layout_type: layout.into(),
            properties: out,
        });
    }
    let order = |r: &HubRule| match r.layout_type.as_str() {
        "para" => 0,
        "inline" => 1,
        "table" => 2,
        "cell" => 3,
        _ => 4,
    };
    result.sort_by(|a, b| {
        order(a)
            .cmp(&order(b))
            .then_with(|| a.native_name.cmp(&b.native_name))
    });
    if ctx.legacy {
        result.push(HubRule {
            key: None,
            native_name: "None".into(),
            group_path: vec![],
            name: "None".into(),
            layout_type: "cell".into(),
            source_node: None,
            properties: HubProperties::default(),
        });
    } else if s.layers.len() > 1 {
        for (j, i) in s.layers.iter().copied().rev().enumerate() {
            let n = s.attr(i, "Name").unwrap_or("");
            b.charge(320 + n.len().saturating_mul(2))?;
            let mut properties = HubProperties::default();
            properties
                .attributes
                .insert("css:z-index".into(), (j + 1).to_string());
            result.push(HubRule {
                key: None,
                native_name: n.into(),
                group_path: vec![],
                name: n.into(),
                layout_type: "layer".into(),
                source_node: Some(safe(i)),
                properties,
            });
        }
    }
    Ok(result)
}
pub(super) fn language(
    tagged: &TaggedDocument,
    source: &ResolvedSource,
    nodes: &[HubPropertyNode],
    catalog: &[HubRule],
    b: &mut Budget,
) -> Result<Option<String>> {
    let mut styles = BTreeMap::new();
    for rule in catalog.iter().filter(|r| r.layout_type == "para") {
        if let (Some(key), Some(lang)) = (&rule.key, rule.properties.attributes.get("xml:lang")) {
            b.charge(key.native_id.len().saturating_mul(8).saturating_add(80))?;
            styles
                .entry(crate::names::unescape_style(&key.native_id).0)
                .or_insert(lang);
        }
    }
    b.charge(tagged.nodes.len().saturating_mul(48))?;
    let mut paragraph = vec![None; tagged.nodes.len()];
    let mut totals: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (i, n) in tagged.nodes.iter().enumerate() {
        let p = n.parent.map(|n| n.get() as usize);
        if n.name
            .as_ref()
            .is_some_and(|q| q.namespace.as_deref() == Some(IDML) && q.local == "genPara")
        {
            let a = &nodes[i].properties.attributes;
            if let Some(lang) = a
                .get("xml:lang")
                .or_else(|| styles.get(a.get("idml2xml:sne")?.as_str()).copied())
            {
                totals.entry(lang).or_insert((0, i));
                paragraph[i] = Some((i, lang.as_str()));
            }
        } else if let Some(parent) = p {
            paragraph[i] = paragraph[parent];
            if let Some((idx, lang)) = paragraph[i]
                && parent != idx
                && let Some(r) = n.run
            {
                let run = &source.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize];
                b.charge(run.text.len())?;
                totals.get_mut(lang).unwrap().0 += run.text.chars().count();
            }
        }
    }
    Ok(totals
        .into_iter()
        .max_by(|a, b| a.1.0.cmp(&b.1.0).then_with(|| b.1.1.cmp(&a.1.1)))
        .map(|(lang, _)| lang.into()))
}

/// The reference keys are evaluated against the emitted catalog before CSS-name
/// normalization. Its order is the document order used by first-attribute lookups.
pub(super) struct RuleIndex(BTreeMap<String, Vec<usize>>);

impl RuleIndex {
    pub(super) fn new(catalog: &[HubRule], b: &mut Budget) -> Result<Self> {
        let mut names = BTreeMap::<String, Vec<usize>>::new();
        for (i, r) in catalog.iter().enumerate() {
            b.charge(96 + r.native_name.len().saturating_mul(12))?;
            let key = if r.layout_type == "layer" {
                r.native_name.clone()
            } else {
                crate::names::style_name(&r.native_name).0
            };
            names.entry(key).or_default().push(i);
        }
        Ok(Self(names))
    }
    pub(super) fn matches(&self, name: &str, b: &mut Budget) -> Result<&[usize]> {
        b.charge(16 + name.len())?;
        let found = self.0.get(name).map_or(&[][..], Vec::as_slice);
        b.charge(found.len())?;
        Ok(found)
    }
    pub(super) fn qualify_role(
        &self,
        role: &mut String,
        layout: &str,
        b: &mut Budget,
    ) -> Result<()> {
        let collision = self.matches(role, b)?.len() > 1;
        b.charge(32 + layout.len() + role.len().saturating_mul(8))?;
        let slug = if role.starts_with("hub:") {
            std::mem::take(role)
        } else {
            crate::names::hub_slug(role)
        };
        *role = if collision {
            format!("{layout}__{slug}")
        } else {
            slug
        };
        Ok(())
    }
    pub(super) fn qualify_rules(&self, catalog: &mut [HubRule], b: &mut Budget) -> Result<()> {
        for (name, indices) in &self.0 {
            if indices.len() < 2 {
                continue;
            }
            for &i in indices {
                let r = &mut catalog[i];
                b.charge(32 + r.layout_type.len() + name.len().saturating_mul(8))?;
                r.name = format!("{}__{}", r.layout_type, crate::names::hub_slug(name));
            }
        }
        Ok(())
    }
}
