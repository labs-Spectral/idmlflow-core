//! Final Hub remapping, derived exclusively from retained stage data.
use super::{serialize::*, *};
mod body;
mod frames;
mod numbering;

pub(crate) fn finalize(
    mut draft: OperationOutput<HubDraft>,
    tagged: &TaggedDocument,
    sorted: &ResolvedSource,
    compound: &CompoundDocument,
    pkg: &Package,
) -> Result<HubDocument> {
    let draft_diagnostics = draft.diagnostics.len();
    let limit = pkg.metadata.limits.max_artifact_bytes.get();
    let mut budget = Budget(limit);
    let source = Source::new(compound, pkg, &mut budget)?;
    let mut w = Writer::new(limit);
    let d = &draft.value;
    let version = d.effective_options.values["hub-version"].as_str().unwrap();
    let legacy = version == "1.0";
    let root = if legacy { "Body" } else { "hub" };
    if matches!(d.effective_options.entrypoint.as_str(), "P001" | "P009") {
        for schema in [
            "http://relaxng.org/ns/structure/1.0",
            "http://purl.oclc.org/dsdl/schematron",
        ] {
            w.raw("<?xml-model href=\"http://www.le-tex.de/resource/schema/hub/")?;
            w.raw(version)?;
            w.raw("/hub.rng\" type=\"application/xml\" schematypens=\"")?;
            w.raw(schema)?;
            w.raw("\"?>")?;
        }
    }
    w.open(root)?;
    for (k, v) in [
        ("xmlns", DB),
        ("xmlns:d", DB),
        ("xmlns:css", CSS),
        ("xmlns:hub", HUB),
        ("xmlns:idml2xml", IDML),
        ("xmlns:xlink", XLINK),
    ] {
        w.attr(k, v)?;
    }
    if !legacy {
        w.attr("xml:lang", d.language.as_deref().unwrap_or(""))?;
    }
    w.attr("version", &format!("5.1-variant le-tex_Hub-{version}"))?;
    w.attr("css:version", &format!("3.0-variant le-tex_Hub-{version}"))?;
    if !legacy {
        w.attr("css:rule-selection-attribute", "role")?;
    }
    w.raw("><info><keywordset role=\"hub\">")?;
    w.context(HubMetadata::BasenameKeyword)?;
    w.raw("<keyword role=\"source-dir-uri\">idml:/</keyword>")?;
    w.context(HubMetadata::ArchiveKeyword)?;
    let mut keyword = |k: &str, v: &str| -> Result<()> {
        w.open("keyword")?;
        w.attr("role", k)?;
        w.raw(">")?;
        w.text(v)?;
        w.close("keyword")
    };
    keyword(
        "source-paths",
        if tagged.srcpaths { "true" } else { "false" },
    )?;
    keyword(
        "used-rules-only",
        if d.effective_options.values["all-styles"] == true {
            "false"
        } else {
            "true"
        },
    )?;
    keyword("formatting-deviations-only", "true")?;
    keyword("source-type", "idml")?;
    keyword(
        "toc-title",
        source
            .xml
            .iter()
            .find_map(|n| {
                n.element_name()
                    .filter(|q| q.local == "TOCStyle")
                    .and_then(|_| n.attribute(None, "Title"))
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(""),
    )?;
    if let Some(chapter) = source.xml.iter().find_map(|n| {
        n.element_name()
            .filter(|q| q.local == "ChapterNumberPreference")
            .and_then(|_| n.attribute(None, "ChapterNumber"))
    }) {
        keyword("chapter-number", chapter)?;
    }
    if let Some(i) = (0..source.xml.len()).find(|&i| {
        source.name(i) == "Page"
            && compound.nodes[i]
                .parent
                .is_some_and(|p| source.name(p.get() as usize) == "Spread")
    }) && let Some(bounds) = source.attr(i, "GeometricBounds")
        && let Some(margins) = source.children[i]
            .iter()
            .find(|&&c| source.name(c) == "MarginPreference")
    {
        let values: Vec<_> = bounds
            .split_whitespace()
            .filter_map(|v| v.parse::<f64>().ok())
            .collect();
        if let [_, x1, _, x2] = values.as_slice()
            && let (Some(left), Some(right)) = (
                source
                    .attr(*margins, "Left")
                    .and_then(|v| v.parse::<f64>().ok()),
                source
                    .attr(*margins, "Right")
                    .and_then(|v| v.parse::<f64>().ok()),
            )
        {
            keyword("type-area-width", &(x2 - x1 - right - left).to_string())?;
        }
    }
    for (element, key) in [
        ("RestartNumbering", "footnote-restart"),
        ("RestartEndnoteNumbering", "endnote-restart"),
    ] {
        if let Some(i) = (0..source.xml.len()).find(|&i| source.name(i) == element) {
            let v = source.text(i, &mut budget)?;
            keyword(
                key,
                if v.starts_with("Dont") || v == "Continuous" {
                    "false"
                } else {
                    "true"
                },
            )?;
        }
    }
    if source.xml.iter().any(|n| {
        n.element_name().is_some_and(|q| {
            q.namespace.as_deref() == Some(crate::compound::PACKAGING) && q.local == "Tags"
        })
    }) {
        let mut tags = String::new();
        for i in 0..source.xml.len() {
            if source.name(i) == "XMLTag"
                && let Some(name) = source.attr(i, "Name")
            {
                budget.charge(name.len() + 1)?;
                if !tags.is_empty() {
                    tags.push(' ');
                }
                tags.push_str(name);
            }
        }
        keyword("tags-list", &tags)?;
    }
    w.close("keywordset")?;
    let catalog = Catalog::new(&d.catalog, legacy, &mut budget)?;
    catalog.write(&mut w, d)?;
    let mut unplaced = d
        .references
        .index_terms
        .iter()
        .filter(|t| t.placement.is_none())
        .peekable();
    if unplaced.peek().is_some() {
        w.raw("<itermset>")?;
        for term in unplaced {
            index_terms::write(&source, term, &Attrs::new(), &mut w)?;
        }
        w.close("itermset")?;
    }
    w.close("info")?;
    let mut body = body::Body::new(d, tagged, sorted, &source, compound, &catalog, &mut budget)?;
    body.render(&mut w, &mut draft.diagnostics, &mut budget)?;
    let endnote_paragraphs = std::mem::take(&mut body.endnote_paragraphs);
    let bare_endnotes = std::mem::take(&mut body.bare_endnotes);
    let media_ids = std::mem::take(&mut body.media_ids);
    w.close(root)?;
    let context_slots = std::mem::take(&mut w.context_slots);
    let xml = w.finish();
    // Validate well-formedness and namespace bindings before assigning a public handle.
    serialize::check_xml(&xml, &pkg.metadata.limits, true)?;
    Ok(HubDocument {
        draft: draft.value,
        diagnostics: draft.diagnostics,
        source_hash: compound.source_hash.clone(),
        xml,
        draft_diagnostics,
        context_slots,
        endnote_paragraphs,
        media_ids,
        bare_endnotes,
        limits: pkg.metadata.limits.clone(),
    })
}

struct Catalog<'a> {
    rules: &'a [HubRule],
    legacy: bool,
    names: BTreeMap<(&'a str, String), &'a HubRule>,
    multiple_layers: bool,
}
impl<'a> Catalog<'a> {
    fn new(rules: &'a [HubRule], legacy: bool, b: &mut Budget) -> Result<Self> {
        let mut names = BTreeMap::new();
        for r in rules {
            b.charge(192 + r.native_name.len().saturating_mul(10))?;
            let raw = crate::names::style_name(&r.native_name).0;
            names.insert((r.layout_type.as_str(), raw), r);
        }
        Ok(Self {
            rules,
            legacy,
            names,
            multiple_layers: rules.iter().filter(|r| r.layout_type == "layer").count() > 1,
        })
    }
    fn role(&self, layout: &str, raw: &str) -> String {
        if self.legacy || raw.starts_with("hub:") {
            return raw.into();
        }
        self.rule(layout, raw)
            .map_or_else(|| crate::names::hub_slug(raw), |rule| rule.name.clone())
    }
    fn rule(&self, layout: &str, raw: &str) -> Option<&'a HubRule> {
        self.names.get(&(layout, raw.to_owned())).copied()
    }
    fn write(&self, w: &mut Writer, d: &HubDraft) -> Result<()> {
        if self.legacy {
            w.raw("<styles>")?;
            for (layout, container) in [
                ("para", "parastyles"),
                ("inline", "inlinestyles"),
                ("table", "tablestyles"),
                ("cell", "cellstyles"),
            ] {
                w.start(container, &Attrs::new())?;
                for rule in self.rules.iter().filter(|r| r.layout_type == layout) {
                    self.write_rule(w, rule)?;
                }
                w.close(container)?;
            }
            return w.close("styles");
        }
        w.raw("<css:rules>")?;
        let used: BTreeSet<_> = d
            .tables
            .iter()
            .flat_map(|t| &t.sections)
            .flat_map(|s| &s.rows)
            .flat_map(|r| &r.entries)
            .filter_map(|e| e.attributes.get("role"))
            .collect();
        for r in self.rules {
            if r.layout_type != "cell"
                || d.effective_options.values["all-styles"] == true
                || used.contains(&r.name)
            {
                self.write_rule(w, r)?;
            }
        }
        for r in self.rules {
            if let Some((suffix, _)) = background(r) {
                w.open("css:rule")?;
                w.attr("name", &format!("{}_{suffix}", r.name))?;
                w.attr("native-name", &format!("{}_{suffix}", r.native_name))?;
                w.attr("layout-type", "object")?;
                for (k, v) in &r.properties.attributes {
                    if let Some(k) = k.strip_prefix("hub:para-")
                        && !matches!(k, "background" | "border")
                        && !k.starts_with("border-padding-")
                    {
                        w.attr(
                            &format!("css:{}", k.replace("background-padding", "padding")),
                            v,
                        )?;
                    }
                }
                w.raw("/>")?;
            }
        }
        w.close("css:rules")
    }
    fn write_rule(&self, w: &mut Writer, r: &HubRule) -> Result<()> {
        let tag = if self.legacy { "style" } else { "css:rule" };
        let raw = crate::names::style_name(&r.native_name).0;
        w.open(tag)?;
        if self.legacy {
            w.attr("role", &raw)?;
        } else {
            w.attr("name", &self.role(&r.layout_type, &raw))?;
            if r.layout_type != "layer" {
                w.attr("native-name", &r.native_name)?;
            }
            w.attr("layout-type", &r.layout_type)?;
            if r.layout_type == "table"
                && !r.properties.attributes.contains_key("css:border-collapse")
            {
                w.attr("css:border-collapse", "collapse")?;
            }
        }
        for (k, v) in &r.properties.attributes {
            if keep(k, v, &r.layout_type)
                && effective_css(k, v, &r.properties.attributes, &r.layout_type, true)
            {
                w.attr(k, clean_value(k, v))?;
            }
        }
        w.raw(">")?;
        for linked in &r.properties.linked_styles {
            w.open("linked-style")?;
            w.attr("name", &crate::names::hub_slug(linked))?;
            w.raw("/>")?;
        }
        if !r.properties.tabs.is_empty() {
            w.raw("<tabs>")?;
            for t in &r.properties.tabs {
                w.start("tab", t)?;
                w.close("tab")?;
            }
            w.close("tabs")?;
        }
        w.close(tag)
    }
}
fn keep(k: &str, v: &str, layout: &str) -> bool {
    if k.starts_with("hub:para-")
        || k.starts_with("hub:numbering-")
        || k.starts_with("hub:restart")
        || k == "hub:same-para-style-spacing"
        || k == "hub:bullet-inline-stylename"
    {
        return false;
    }
    if (k == "css:line-height" || k == "css:font-variant" && layout == "para") && v == "normal"
        || k.starts_with("css:padding-") && v.starts_with('-')
        || matches!(k, "css:border-top" | "css:border-bottom")
    {
        return false;
    }
    k.starts_with("css:")
        || k.starts_with("hub:")
        || k.starts_with("xml:")
        || matches!(
            k,
            "remap"
                | "role"
                | "condition"
                | "linkend"
                | "colname"
                | "namest"
                | "nameend"
                | "morerows"
                | "orient"
                | "tabstyle"
        )
}
fn background(r: &HubRule) -> Option<(&'static str, &'static str)> {
    let a = &r.properties.attributes;
    match (
        a.get("hub:para-background").is_some_and(|s| s == "true"),
        a.get("hub:para-border").is_some_and(|s| s == "true"),
    ) {
        (true, true) => Some((
            "para-background-para-border",
            "hub:para-background hub:para-border",
        )),
        (true, false) => Some(("para-background", "hub:para-background")),
        (false, true) => Some(("para-border", "hub:para-border")),
        _ => None,
    }
}

fn clean_value<'a>(key: &str, value: &'a str) -> &'a str {
    if key == "css:text-decoration-width" && value == "-9999pt" {
        "1pt"
    } else if key.contains("color") && value.split_ascii_whitespace().count() == 3 {
        "device-cmyk(0,0,0,1)"
    } else {
        value
    }
}
fn effective_css(key: &str, value: &str, a: &Attrs, layout: &str, rule: bool) -> bool {
    if (key == "css:text-decoration-offset" && value == "-9999pt")
        || matches!(
            key,
            "css:text-decoration-width"
                | "css:text-decoration-offset"
                | "css:text-decoration-color"
                | "css:text-decoration-style"
        ) && a
            .get("css:text-decoration-line")
            .is_some_and(|v| v == "none")
    {
        return false;
    }
    if rule && layout == "para" && key == "css:display" && value == "block" {
        return false;
    }
    let none = |k: &str| a.get(k).is_some_and(|v| v == "none");
    if layout == "para"
        && key == "css:border-width"
        && none("css:border-top")
        && none("css:border-bottom")
    {
        return false;
    }
    for side in ["top", "bottom"] {
        let border = format!("css:border-{side}");
        if none(&border)
            && (key.starts_with(&(border.clone() + "-")) || key == format!("css:padding-{side}"))
            && !(key == "css:border-top-width" && value == "0pt")
        {
            return false;
        }
    }
    true
}

fn generated(n: &TaggedNode, local: &str) -> bool {
    n.origin == TagOrigin::Generated
        && n.name
            .as_ref()
            .is_some_and(|q| q.namespace.as_deref() == Some(IDML) && q.local == local)
}
