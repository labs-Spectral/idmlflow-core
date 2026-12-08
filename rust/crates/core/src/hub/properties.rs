use super::*;
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Clause {
    tag: String,
    line: u32,
    eq: Option<String>,
    r#match: Option<String>,
    target_name: Option<String>,
    target_value: Option<String>,
    r#type: Option<String>,
    #[serde(skip)]
    regex: Option<Regex>,
}
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Declaration {
    id: String,
    line: u32,
    disposition: String,
    name: String,
    r#type: Option<String>,
    target_name: Option<String>,
    hubversion: Option<String>,
    rules: Vec<Clause>,
}
pub(super) struct Registry {
    rules: BTreeMap<String, Vec<Declaration>>,
    pub summary: PropertyInventory,
}
pub(super) static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct File {
        properties: Vec<Declaration>,
    }
    let file: File = serde_json::from_str(include_str!("../../data/property-map.json"))
        .expect("audited property map");
    let mut reg = Registry {
        rules: BTreeMap::new(),
        summary: PropertyInventory::default(),
    };
    for mut d in file.properties {
        match d.disposition.as_str() {
            "mapped" => reg.summary.mapped += 1,
            "explicit_ignore" => reg.summary.ignored += 1,
            "explicitly_unimplemented_ignore" => reg.summary.declared_unsupported += 1,
            _ => unreachable!(),
        }
        for r in &mut d.rules {
            if r.tag == "val" {
                reg.summary.value_rules += 1;
            }
            if let Some(p) = &r.r#match {
                // XPath whitespace is the four XML spaces; \W is P, Z or C, and \d is Nd.
                let pattern = p
                    .replace(r"\s", r"[ \t\r\n]")
                    .replace(r"\W", r"[\p{P}\p{Z}\p{C}]")
                    .replace(r"\d", r"\p{Nd}");
                r.regex = Some(Regex::new(&pattern).expect("audited XPath regexp"));
            }
        }
        reg.rules.entry(d.name.clone()).or_default().push(d);
    }
    reg
});

/// Native graphical properties used on paragraph/character ranges. The audited rule table
/// includes border, shading and text decoration families as well as typographic CSS.
pub(crate) fn graphical_property(k: &str) -> bool {
    if matches!(k, "Hidden" | "Visible" | "AppliedConditions") {
        return false;
    }
    REGISTRY.rules.get(k).is_some_and(|rules| {
        rules.iter().any(|rule| {
            rule.target_name.as_deref().is_some_and(|target| {
                target.starts_with("css:")
                    || target.starts_with("hub:para-")
                    || target == "hub:same-para-style-spacing"
            }) || rule.rules.iter().any(|clause| {
                clause
                    .target_name
                    .as_deref()
                    .is_some_and(|target| target.starts_with("css:"))
            })
        })
    }) || matches!(
        k,
        "FontStyle"
            | "FillTint"
            | "StrokeTint"
            | "BaselineShift"
            | "Skew"
            | "Capitalization"
            | "Justification"
            | "KerningMethod"
            | "KerningValue"
            | "Ligatures"
    )
}
// The audited add-properties phase emits attributes and removal instructions.
// A native style groups its whole sequence before the base/child overlay.
// Content attributes instead take effect in emission order.
enum Effect {
    Set(String, String),
    Remove(String),
}
#[derive(Default)]
pub(super) struct EmittedAttributes(Vec<Effect>);
impl EmittedAttributes {
    pub(super) fn insert(&mut self, k: String, v: String) {
        self.0.push(Effect::Set(k, v));
    }
    pub(super) fn remove(&mut self, k: &str) {
        self.0.push(Effect::Remove(k.into()));
    }
    fn apply_one(effect: Effect, target: &mut Attrs) {
        match effect {
            Effect::Set(k, v) => set(target, &k, v),
            Effect::Remove(k) => {
                target.remove(&k);
            }
        }
    }
    pub(super) fn overlay(self, target: &mut Attrs) {
        for effect in self.0 {
            Self::apply_one(effect, target)
        }
    }
    pub(super) fn overlay_style(self, target: &mut Attrs, b: &mut Budget) -> Result<()> {
        // XSL for-each-group visits groups at their first occurrence. This order
        // remains observable to following-sibling predicates in properties2atts.
        let mut positions = BTreeMap::new();
        let mut groups = Vec::new();
        for effect in &self.0 {
            if let Effect::Set(k, v) = effect {
                b.charge(80usize.saturating_add(k.len()).saturating_add(v.len()))?;
                let pos = *positions.entry(k.as_str()).or_insert_with(|| {
                    let next = groups.len();
                    groups.push((k.as_str(), Vec::<&str>::new()));
                    next
                });
                let values = &mut groups[pos].1;
                b.charge(values.len().saturating_mul(v.len().saturating_add(1)))?;
                if !values.contains(&v.as_str()) {
                    values.push(v);
                }
            }
        }
        for (key, values) in groups {
            set(target, key, values.join(" "));
        }
        for effect in self.0 {
            if !matches!(effect, Effect::Set(..)) {
                Self::apply_one(effect, target)
            }
        }
        Ok(())
    }
}
pub(super) struct Input<'a> {
    pub key: &'a str,
    pub value: &'a str,
    pub owner: &'a str,
    pub source: Option<usize>,
    pub owner_node: Option<usize>,
    pub element: bool,
}
pub(super) fn apply(
    ctx: &Context<'_>,
    p: Input<'_>,
    out: &mut HubProperties,
    b: &mut Budget,
) -> Result<()> {
    let mut emitted = EmittedAttributes::default();
    emit(ctx, p, out, &mut emitted, b)?;
    emitted.overlay(&mut out.attributes);
    Ok(())
}
pub(super) fn emit(
    ctx: &Context<'_>,
    p: Input<'_>,
    out: &mut HubProperties,
    emitted: &mut EmittedAttributes,
    b: &mut Budget,
) -> Result<()> {
    let Input {
        key, value, source, ..
    } = p;
    b.charge(
        key.len()
            .saturating_add(value.len())
            .saturating_mul(4)
            .saturating_add(128),
    )?;
    let mut found = false;
    if let Some(ds) = REGISTRY.rules.get(key) {
        let max = ds
            .iter()
            .filter_map(|d| d.hubversion.as_deref())
            .filter(|v| version(v).unwrap() <= ctx.version)
            .max();
        for d in ds {
            if d.hubversion.is_some() && d.hubversion.as_deref() != max {
                continue;
            }
            found = true;
            let mut trace = PropertyTrace {
                rule_id: &d.id,
                line: d.line,
                source_node: source.map(safe),
                matched_lines: vec![],
            };
            b.charge(112)?;
            let outcome = match d.disposition.as_str() {
                "explicit_ignore" => PropertyOutcome::Ignored(trace),
                "explicitly_unimplemented_ignore" => PropertyOutcome::DeclaredUnsupported(trace),
                _ => {
                    primitive(ctx, &p, d, out, emitted, b)?;
                    for r in &d.rules {
                        b.charge(value.len().saturating_add(1))?;
                        let text = if r.tag == "context" { p.owner } else { value };
                        if r.eq.as_deref() == Some(text)
                            || r.regex.as_ref().is_some_and(|re| re.is_match(text))
                        {
                            trace.matched_lines.push(r.line);
                            if r.tag == "val"
                                && let Some(target) =
                                    d.target_name.as_ref().or(r.target_name.as_ref())
                            {
                                let mapped = if r.r#type.as_deref() == Some("length") {
                                    values::length(value, false)?
                                } else {
                                    r.target_value.clone().unwrap_or_default()
                                };
                                b.charge(target.len() + mapped.len() + 64)?;
                                emitted.insert(target.clone(), mapped);
                            }
                        }
                    }
                    PropertyOutcome::Mapped(trace)
                }
            };
            out.outcomes.push(outcome);
        }
    }
    if !found {
        let local = key.rsplit(['}', ':', '/']).next().unwrap_or(key);
        emitted.insert(format!("idml2xml:{local}"), value.into());
        out.outcomes.push(PropertyOutcome::Unlisted {
            name: key.into(),
            source_node: source.map(safe),
        });
    }
    Ok(())
}
fn set(a: &mut Attrs, k: &str, v: String) {
    // These controls are ordinary emitted attributes. Only a following
    // control with the specified *grouped* value suppresses earlier CSS.
    if v == "None" {
        for (control, radius) in [
            ("idml2xml:TopLeftCornerOption", "css:border-top-left-radius"),
            (
                "idml2xml:TopRightCornerOption",
                "css:border-top-right-radius",
            ),
            (
                "idml2xml:BottomLeftCornerOption",
                "css:border-bottom-left-radius",
            ),
            (
                "idml2xml:BottomRightCornerOption",
                "css:border-bottom-right-radius",
            ),
        ] {
            if k == control || k == "idml2xml:CornerOption" {
                a.remove(radius);
            }
        }
    } else if k == "idml2xml:EnableStrokeAndCornerOptions" && v == "false" {
        for side in ["", "top-", "right-", "bottom-", "left-"] {
            for field in ["width", "color", "style", "color-text-color"] {
                a.remove(&format!("css:border-{side}{field}"));
            }
        }
    }
    if k == "css:text-decoration-line" {
        let old = a.get(k).map(String::as_str).unwrap_or("");
        let mut parts = vec![];
        for s in ["line-through", "underline"] {
            let last = old
                .split_ascii_whitespace()
                .chain(v.split_ascii_whitespace())
                .rfind(|t| t.starts_with(s));
            if last == Some(s) {
                parts.push(s)
            }
        }
        a.insert(
            k.into(),
            if parts.is_empty() {
                "none".into()
            } else {
                parts.join(" ")
            },
        );
    } else {
        a.insert(k.into(), v);
    }
}
fn bullet(s: &Source<'_>, i: usize) -> Result<String> {
    if s.attr(i, "BulletCharacterType") == Some("GlyphWithFont") {
        return Ok("'•'".into());
    }
    let code = s
        .attr(i, "BulletCharacterValue")
        .and_then(|v| v.parse::<u32>().ok())
        .and_then(char::from_u32)
        .filter(|c| {
            matches!(*c, '\t' | '\r' | '\n')
                || (*c >= ' ' && !matches!(*c, '\u{fffe}' | '\u{ffff}'))
        })
        .ok_or_else(|| invalid("Invalid Unicode bullet"))?;
    Ok(format!("'{code}'"))
}
fn primitive(
    ctx: &Context<'_>,
    p: &Input<'_>,
    d: &Declaration,
    out: &mut HubProperties,
    emitted: &mut EmittedAttributes,
    b: &mut Budget,
) -> Result<()> {
    let Some(kind) = d.r#type.as_deref() else {
        return Ok(());
    };
    let s = &ctx.source;
    let (k, v) = (p.key, p.value);
    let owner_attr = |key: &str| p.owner_node.and_then(|i| s.attr(i, key));
    let target = d.target_name.as_deref().unwrap_or(k);
    let value = match kind {
        "linear" => {
            if matches!(target, "hub:drop-cap-chars" | "css:initial-letter")
                && v.trim()
                    .parse::<i64>()
                    .map_err(|_| invalid("Invalid drop-cap integer"))?
                    == 0
            {
                return Ok(());
            }
            v.into()
        }
        "passthru" => v.into(),
        "length" => values::length(
            v,
            matches!(
                k,
                "idml2xml:width" | "idml2xml:height" | "idml2xml:top" | "idml2xml:left"
            ) && p.owner != "genTable",
        )?,
        "one-thousandth-em-length" => values::tracking(v)?,
        "percentage" => {
            if let Some(n) = values::percentage(v)? {
                n
            } else {
                return Ok(());
            }
        }
        "numbering-family" => {
            if v == "NumberingList/$ID/[Default]" {
                String::new()
            } else {
                v.strip_prefix("NumberingList/").unwrap_or(v).into()
            }
        }
        "position" => {
            if v == "Normal" {
                return Ok(());
            }
            let w = v.strip_prefix("OT").unwrap_or(v).to_lowercase();
            if p.owner == "TextDefault" {
                w.replace("script", "")
            } else {
                out.wrappers.push(w);
                return Ok(());
            }
        }
        "lang" => return Ok(()),
        "color" => {
            let target = d
                .rules
                .iter()
                .find(|r| {
                    r.tag == "context" && r.regex.as_ref().is_some_and(|rx| rx.is_match(p.owner))
                })
                .and_then(|r| r.target_name.as_deref())
                .unwrap_or(target);
            let factor = if matches!(k, "UnderlineColor" | "StrokeColor") {
                let t = owner_attr(if k == "UnderlineColor" {
                    "UnderlineTint"
                } else {
                    "StrokeTint"
                })
                .unwrap_or("100");
                if t == "-1" {
                    1.
                } else {
                    values::number(t)? / 100.
                }
            } else {
                1.
            };
            return values::color(ctx, target, v, factor, emitted, b);
        }
        "condition" => {
            if !v.trim().is_empty() {
                emitted.insert("remap".into(), "HiddenText".into());
                emitted.insert("condition".into(), v.replace("Condition/", ""));
                for id in v.split_ascii_whitespace() {
                    for &i in s.conditions.get(id).into_iter().flatten() {
                        let Some(visible) = s.attr(i, "Visible") else {
                            continue;
                        };
                        emit(
                            ctx,
                            Input {
                                key: "Visible",
                                value: visible,
                                owner: "Condition",
                                source: Some(i),
                                owner_node: Some(i),
                                element: false,
                            },
                            out,
                            emitted,
                            b,
                        )?;
                    }
                }
            }
            return Ok(());
        }
        "bullet-char" => bullet(
            s,
            p.source
                .filter(|_| p.element)
                .ok_or_else(|| invalid("Expected a bullet property element"))?,
        )?,
        "list-type-declaration" => {
            let a = &mut *emitted;
            if v == "NoList" {
                a.remove(target);
                a.insert("css:display".into(), "block".into());
                a.insert(k.into(), v.into());
                return Ok(());
            }
            a.insert("css:display".into(), "list-item".into());
            match v {
                "NumberedList" => {
                    if owner_attr("NumberingExpression") == Some("") {
                        a.remove("css:display");
                        a.insert(k.into(), v.into());
                    }
                    "idml2xml:numbered".into()
                }
                "BulletList" => {
                    let found = if let Some(i) = p.owner_node {
                        b.charge(s.end[i] - i)?;
                        s.properties(i).find(|&p| s.name(p) == "BulletChar")
                    } else {
                        None
                    };
                    match found {
                        None => "disc".into(),
                        Some(i)
                            if matches!(
                                s.attr(i, "BulletCharacterType"),
                                Some("UnicodeOnly" | "UnicodeWithFont")
                            ) =>
                        {
                            match s.attr(i, "BulletCharacterValue") {
                                Some("8226") => "disc".into(),
                                Some("8211" | "8212" | "8722") => "hyphen".into(),
                                Some("10003") => "check".into(),
                                Some("9702") => "circle".into(),
                                Some("9670") => "diamond".into(),
                                Some("9725") => "box".into(),
                                Some("9726") => "square".into(),
                                _ => bullet(s, i)?,
                            }
                        }
                        _ => format!("'{}'", owner_attr("BulletChar").unwrap_or("")),
                    }
                }
                _ => return Ok(()),
            }
        }
        "style-link" => {
            if v != "n" {
                let n = crate::names::style_name(v).0;
                if ctx.legacy {
                    emitted.insert("parastyle".into(), n);
                } else {
                    out.linked_styles.push(n);
                }
            }
            return Ok(());
        }
        "tablist" => {
            if let Some(i) = p.source.filter(|_| p.element) {
                let mut tabs = vec![];
                for &item in &s.children[i] {
                    b.charge(48)?;
                    if s.name(item) != "ListItem" {
                        continue;
                    }
                    let mut tab = HubProperties::default();
                    for &prop in &s.children[item] {
                        let name = s.name(prop);
                        if name.is_empty() {
                            continue;
                        }
                        apply(
                            ctx,
                            Input {
                                key: &format!("ListItem/{name}"),
                                value: &s.text(prop, b)?,
                                owner: "ListItem",
                                owner_node: Some(item),
                                source: Some(prop),
                                element: true,
                            },
                            &mut tab,
                            b,
                        )?;
                    }
                    tabs.push(tab.attributes);
                    out.outcomes.extend(tab.outcomes);
                }
                if !tabs.is_empty() {
                    out.tabs = tabs
                }
            }
            return Ok(());
        }
        _ => unreachable!("unknown audited primitive"),
    };
    emitted.insert(target.into(), value);
    Ok(())
}

pub(super) fn finish(
    out: &mut HubProperties,
    style: &Attrs,
    ctx: &Context,
    b: &mut Budget,
) -> Result<()> {
    let a = &mut out.attributes;
    if let Some(font) = a.get_mut("css:font-style")
        && font.split_ascii_whitespace().count() > 1
    {
        *font = font
            .split_ascii_whitespace()
            .filter(|v| *v != "normal")
            .collect::<Vec<_>>()
            .join(" ");
    }
    if !ctx.legacy {
        values::finish_colors(a, style)?;
    }
    if ctx.numeric_weight
        && let Some(value) = a.get_mut("css:font-weight")
    {
        let number = match value.to_lowercase().replace('-', "").as_str() {
            "thin" => "100",
            "extralight" | "ultralight" => "200",
            "light" => "300",
            "normal" | "regular" => "400",
            "medium" => "500",
            "semibold" | "ultrabold" => "600",
            "bold" => "700",
            "extrabold" => "800",
            "black" | "heavy" => "900",
            _ => "",
        };
        if !number.is_empty() {
            *value = number.into();
        }
    }
    if a.get("css:list-style-type")
        .is_some_and(|v| v == "idml2xml:numbered")
    {
        a.retain(|k, _| !k.starts_with("css:pseudo-marker"));
        let prop = |k: &str| a.get(k).or_else(|| style.get(k)).map(String::as_str);
        let example = prop("numbering-format");
        let picture = prop("numbering-expression");
        let level = prop("numbering-level");
        b.charge(
            256 + (example.map_or(0, str::len)
                + picture.map_or(0, str::len)
                + level.map_or(0, str::len))
            .saturating_mul(4),
        )?;
        let kind = match (example, picture, level) {
            (Some(s), Some(p), Some(_)) => {
                if s.trim_start_matches('0').starts_with('1') {
                    "decimal".into()
                } else {
                    match s.chars().next() {
                        Some('a') => "lower-alpha".into(),
                        Some('A') => "upper-alpha".into(),
                        Some('i') => "lower-roman".into(),
                        Some('I') => "upper-roman".into(),
                        _ if s.starts_with("None") => "none".into(),
                        _ => format!("{s}__{p}"),
                    }
                }
            }
            _ => "underspecified".into(),
        };
        let (picture, level) = (
            picture.unwrap_or("").to_owned(),
            level.unwrap_or("").to_owned(),
        );
        if a.get("numbering-starts-at").map(String::as_str) != Some("1") {
            let starts = prop("numbering-starts-at").unwrap_or("");
            b.charge(starts.len().saturating_add(64))?;
            let starts = starts.to_owned();
            a.insert("hub:numbering-starts-at".into(), starts);
        }
        if let Some(marker) = a
            .get("numbering-inline-stylename")
            .filter(|v| v.as_str() != "CharacterStyle/$ID/[No character style]")
        {
            b.charge(marker.len().saturating_mul(8).saturating_add(96))?;
            let normalized = crate::names::style_name(marker).0;
            a.insert("hub:numbering-inline-stylename".into(), normalized);
        }
        a.insert("hub:numbering-picture-string".into(), picture);
        a.insert("hub:numbering-level".into(), level);
        a.insert("css:list-style-type".into(), kind);
    } else if a
        .get("BulletsAndNumberingListType")
        .is_some_and(|v| v == "NoList")
    {
        a.retain(|k, _| !k.starts_with("css:pseudo-marker"));
    }
    if a.get("css:pseudo-marker_font-family")
        .is_some_and(|v| v == "$ID/")
    {
        a.remove("css:pseudo-marker_font-family");
    }
    let x = a
        .remove("css:_transform_scaleX")
        .map(|s| values::number(&s))
        .transpose()?;
    let y = a
        .remove("css:_transform_scaleY")
        .map(|s| values::number(&s))
        .transpose()?;
    match (x.unwrap_or(1.), y.unwrap_or(1.)) {
        (1., 1.) => (),
        (x, y) if x == y => {
            a.insert("css:transform".into(), format!("scale({x})"));
        }
        (1., y) => {
            a.insert("css:transform".into(), format!("scaleY({y})"));
        }
        (x, 1.) => {
            a.insert("css:transform".into(), format!("scaleX({x})"));
        }
        (x, y) => {
            a.insert("css:transform".into(), format!("scale({x}, {y})"));
        }
    }
    if a.get("css:text-decoration-line")
        .is_some_and(|v| v == "none")
    {
        for k in ["width", "offset", "color", "style"] {
            a.remove(&format!("css:text-decoration-{k}"));
        }
    }
    Ok(())
}
pub(super) fn tagged(
    ctx: &Context<'_>,
    tagged: &TaggedDocument,
    catalog: &[HubRule],
    duplicate_table_css: &mut Vec<(usize, String)>,
    b: &mut Budget,
) -> Result<Vec<HubPropertyNode>> {
    const EMBEDDED: &str = "{http://transpect.io/idml2xml}tag-source";
    let s = &ctx.source;
    b.charge(tagged.nodes.len().saturating_mul(256))?;
    let mut inside_properties = Vec::with_capacity(tagged.nodes.len());
    let mut outputs = Vec::with_capacity(tagged.nodes.len());
    let mut by_name = BTreeMap::new();
    for r in catalog {
        by_name.insert(
            (r.layout_type.as_str(), r.native_name.as_str()),
            &r.properties.attributes,
        );
    }
    let empty = Attrs::new();
    for (idx, n) in tagged.nodes.iter().enumerate() {
        let src = n.source_node.map(|v| v.get() as usize);
        let owner = n.name.as_ref().map_or("", |q| q.local.as_str());
        let mut out = HubProperties::default();
        let parent = n.parent.map(|p| p.get() as usize);
        let property_container = native_properties(n);
        let property_child = parent
            .and_then(|p| tagged.nodes[p].name.as_ref())
            .is_some_and(|q| q.namespace.is_none() && q.local == "Properties");
        let consumed = property_container || parent.is_some_and(|p| inside_properties[p]);
        inside_properties.push(consumed);
        if consumed {
            if property_child
                && n.name.is_some()
                && let Some(i) = src
                && let Some(grand) = parent.and_then(|p| tagged.nodes[p].parent)
            {
                let p = &tagged.nodes[grand.get() as usize];
                let key = n.name.as_ref().unwrap();
                let value = s.text(i, b)?;
                if key.local != "BasedOn"
                    && !(key.local == "SameParaStyleSpacing" && value == "SetIgnore")
                {
                    let target: &mut HubPropertyNode = &mut outputs[grand.get() as usize];
                    apply(
                        ctx,
                        Input {
                            key: &name(key.namespace.as_deref(), &key.local),
                            value: &value,
                            source: src,
                            owner_node: p.source_node.map(|n| n.get() as usize),
                            owner: p.name.as_ref().map_or("", |q| q.local.as_str()),
                            element: true,
                        },
                        &mut target.properties,
                        b,
                    )?;
                }
            }
        } else if n.attributes.get(EMBEDDED).is_some_and(|v| v == "embedded") {
            for (k, v) in &n.attributes {
                b.charge(96 + k.len() + v.len())?;
                if k != EMBEDDED {
                    out.attributes.insert(k.clone(), v.clone());
                }
            }
        } else {
            // The tagged tree stores attributes by expanded name. Replay native attributes in document order,
            // then synthesized attributes. A generated value has a tagged owner but may have no
            // single physical attribute (for example, a consolidated paragraph).
            let mut handled = BTreeSet::new();
            if let Some(i) = src {
                for attr in s.xml[i].attributes() {
                    b.charge(
                        64 + attr.name.local.len()
                            + attr.name.namespace.as_ref().map_or(0, String::len),
                    )?;
                    let raw = match &attr.name.namespace {
                        Some(ns) => format!("{{{ns}}}{}", attr.name.local),
                        None => attr.name.local.clone(),
                    };
                    if let Some((k, v)) = n.attributes.get_key_value(&raw)
                        && *v == attr.value
                    {
                        apply(
                            ctx,
                            Input {
                                key: &tagged_name(k),
                                value: v,
                                owner,
                                source: src,
                                owner_node: src,
                                element: false,
                            },
                            &mut out,
                            b,
                        )?;
                        handled.insert(k.as_str());
                    }
                }
            }
            for (k, v) in &n.attributes {
                if !handled.contains(k.as_str()) {
                    apply(
                        ctx,
                        Input {
                            key: &tagged_name(k),
                            value: v,
                            owner,
                            source: None,
                            owner_node: src,
                            element: false,
                        },
                        &mut out,
                        b,
                    )?;
                }
            }
        }
        outputs.push(HubPropertyNode {
            tagged_node: safe(idx),
            properties: out,
        });
    }
    for node in &mut outputs {
        let props = &mut node.properties;
        let style = [
            ("aid:cstyle", "inline"),
            ("aid:pstyle", "para"),
            ("aid5:cellstyle", "cell"),
            ("aid5:tablestyle", "table"),
            ("idml2xml:objectstyle", "object"),
        ]
        .into_iter()
        .find_map(|(a, t)| {
            let v = props.attributes.get(a)?;
            by_name.get(&(t, v.as_str())).copied()
        })
        .unwrap_or(&empty);
        finish(props, style, ctx, b)?;
        // CALS border comparisons precede redundant style cleanup. Keep local overrides
        // available through that pass, then restore the exported property view.
        let i = node.tagged_node.get() as usize;
        let table_element = tagged.nodes[i]
            .attributes
            .contains_key("{http://ns.adobe.com/AdobeInDesign/4.0/}table");
        if table_element {
            for (k, v) in &props.attributes {
                b.charge(1 + k.len() + v.len())?;
                if (k.starts_with("css:") || k == "xml:lang") && style.get(k) == Some(v) {
                    b.charge(32 + k.len())?;
                    duplicate_table_css.push((i, k.clone()));
                }
            }
        }
        props.attributes.retain(|k, v| {
            !values::tint_attribute(k)
                && (table_element
                    || !((k.starts_with("css:") || k == "xml:lang") && style.get(k) == Some(v)))
        });
    }
    Ok(outputs)
}
