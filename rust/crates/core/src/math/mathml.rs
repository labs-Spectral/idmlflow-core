mod characters;
mod structures;
mod templates;
use super::{fontmaps::Maps, tree::*, *};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn color_range(mut root: Node) -> Node {
    let mut black = BTreeSet::new();
    let mut defs = Vec::new();
    fn transform(n: &mut Node, black: &BTreeSet<String>) {
        n.kids.retain(|c| {
            c.name != "#text" || !c.value.trim_matches([' ', '\n', '\r', '\t']).is_empty()
        });
        if matches!(n.name.as_str(), "r" | "g" | "b")
            && let Ok(v) = n.scalar().parse::<u64>()
        {
            n.kids = vec![text(&((v * 255 + 500) / 1000).to_string())];
        }
        for i in 0..n.kids.len() {
            if n.kids[i].name == "color_def"
                && let Some(index) = n
                    .kids
                    .get(i + 1)
                    .filter(|e| e.name == "color")
                    .and_then(|e| e.children("color_def_index").next())
                    .cloned()
            {
                n.kids[i].kids.push(index);
            }
            transform(&mut n.kids[i], black);
        }
        if !n.kids.iter().any(|c| c.name == "color") {
            return;
        }
        let mut group = None;
        for c in std::mem::take(&mut n.kids) {
            if c.name == "color_def" {
                continue;
            }
            if c.name == "color" {
                let index = c.field("color_def_index");
                group = if index == "0" || black.contains(index) {
                    None
                } else {
                    n.kids.push(el("color_range", vec![]).attr("index", index));
                    Some(n.kids.len() - 1)
                };
            }
            if let Some(i) = group {
                n.kids[i].kids.push(c)
            } else {
                n.kids.push(c)
            }
        }
    }
    root.visit(&mut |p| {
        for (i, d) in p
            .kids
            .iter()
            .enumerate()
            .filter(|(_, d)| d.name == "color_def")
        {
            let mut copy = d.clone();
            if let Some(index) = p
                .kids
                .get(i + 1)
                .filter(|e| e.name == "color")
                .and_then(|c| c.children("color_def_index").next())
            {
                if d.children("rgb")
                    .flat_map(|r| &r.kids)
                    .all(|c| c.scalar() == "0")
                {
                    black.insert(index.scalar().to_owned());
                }
                copy.kids.push(index.clone());
            }
            defs.push(copy);
        }
    });
    for d in &mut defs {
        transform(d, &black)
    }
    transform(&mut root, &black);
    defs.append(&mut root.kids);
    root.kids = defs;
    root
}

struct Projection<'a> {
    version3: bool,
    sizes: [String; 7],
    prefs: Vec<&'a Node>,
    fonts: Vec<&'a Node>,
    styles: Vec<&'a Node>,
    legacy_fonts: Vec<&'a Node>,
    size_before: BTreeMap<usize, &'a Node>,
    parent: BTreeMap<usize, &'a Node>,
    colors: BTreeMap<String, String>,
    left: u64,
    debug: bool,
    messages: Vec<(&'static str, String)>,
}
pub(super) fn project(
    root: &Node,
    limits: &Limits,
    debug: bool,
) -> R<(Node, Vec<(&'static str, String)>)> {
    let eq = root
        .children("mtef")
        .next()
        .ok_or_else(|| invalid("Missing MTEF equation"))?;
    let mut ctx = Projection {
        version3: eq.field("mtef_version") == "3",
        sizes: ["12pt", "58%", "42%", "150%", "100%", "75%", "150%"].map(String::from),
        prefs: vec![],
        fonts: vec![],
        styles: vec![],
        legacy_fonts: vec![],
        size_before: BTreeMap::new(),
        parent: BTreeMap::new(),
        colors: BTreeMap::new(),
        left: limits.max_artifact_bytes.get(),
        debug,
        messages: vec![],
    };
    let mut marker = None;
    root.visit(&mut |n| {
        for c in &n.kids {
            ctx.parent.insert(c.id, n);
        }
        match n.name.as_str() {
            "styles" => ctx.prefs.push(n),
            "font_def" => ctx.fonts.push(n),
            "font_style_def" => ctx.styles.push(n),
            "font" => ctx.legacy_fonts.push(n),
            "full" | "sub" | "sub2" | "sym" | "subsym" | "size" => marker = Some(n),
            "char" => {
                if let Some(m) = marker {
                    ctx.size_before.insert(n.id, m);
                }
            }
            "color_def" => {
                if let Some(rgb) = n.children("rgb").next() {
                    let s = ["r", "g", "b"]
                        .iter()
                        .map(|k| match rgb.field(k).parse::<u32>().unwrap_or(0) {
                            0 => "00".into(),
                            v => format!("{v:X}"),
                        })
                        .collect::<String>();
                    if s != "000000" {
                        ctx.colors
                            .insert(n.field("color_def_index").into(), format!("#{s}"));
                    }
                }
            }
            _ => {}
        }
    });
    if let Some(prefs) = eq.children("eqn_prefs").next() {
        ctx.read_sizes(prefs)?;
    }
    let start = if ctx.version3 {
        0
    } else {
        eq.kids
            .iter()
            .position(|n| n.name == "eqn_prefs")
            .map_or(eq.kids.len(), |i| i + 1)
    };
    let mut result = el("math", ctx.sequence(&eq.kids[start..])?);
    if eq.field("equation_options") == "block" {
        result = result.attr("display", "block")
    }
    Ok((result, ctx.messages))
}
impl Projection<'_> {
    fn charge(&mut self, n: usize) -> R<()> {
        self.left = self.left.checked_sub(n as u64).ok_or_else(limit)?;
        Ok(())
    }
    fn sequence(&mut self, items: &[Node]) -> R<Vec<Node>> {
        let mut nodes = vec![];
        for item in items {
            nodes.extend(self.node(item)?)
        }
        Ok(nodes)
    }
    fn node(&mut self, n: &Node) -> R<Vec<Node>> {
        self.charge(32)?;
        Ok(match n.name.as_str() {
            "slot" => {
                let mut nudges = vec![];
                fn collect(slot: &Node, out: &mut Vec<Node>) {
                    for c in &slot.kids {
                        if c.name == "nudge" {
                            out.push(nudge(c))
                        } else if c.name != "slot" {
                            collect(c, out)
                        }
                    }
                }
                collect(n, &mut nudges);
                nudges.extend(self.sequence(&n.kids)?);
                vec![el("mrow", nudges)]
            }
            "tmpl" => self.template(n)?,
            "pile" => vec![self.pile(n)?],
            "matrix" => vec![self.matrix(n)?],
            "char" => self.character(n)?,
            "nudge" => vec![nudge(n)],
            "color_range" => {
                let kids = self.sequence(&n.kids)?;
                if let Some(color) = self.colors.get(n.get("index")) {
                    vec![el("mrow", kids).attr("mathcolor", color)]
                } else {
                    kids
                }
            }
            "options" | "end" | "full" | "mtef_version" | "platform" | "product"
            | "product_version" | "product_subversion" | "size" | "sub" | "sub2" | "symbol"
            | "sym" | "subsym" | "font" | "font_def" | "font_style_def" => vec![],
            _ => {
                if self.debug {
                    self.charge(128 + n.name.len())?;
                    self.messages.push((
                        "unmatched_mtef_element",
                        format!("Unmatched Element: {}", n.name),
                    ));
                }
                vec![]
            }
        })
    }
}
fn nudge(n: &Node) -> Node {
    Node {
        name: "?mtef2mml".into(),
        value: format!(
            "element nudge not supported in mathml. values dx: {} dy: {}",
            n.field("dx"),
            n.field("dy")
        ),
        ..Default::default()
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    #[test]
    fn charges_reused_preference_before_allocating_character_attributes() {
        let mut limits: Limits=serde_json::from_value(serde_json::json!({"maxPackageBytes":100000,"maxEntries":64,"maxPartBytes":100000,"maxExpandedBytes":100000,"maxXmlDepth":80,"maxXmlNodes":20000,"maxXmlTextBytes":100000,"maxMediaCacheBytes":100000,"maxArtifactBytes":100000})).unwrap();
        let sizes = format!(
            "<sizes><unit>2</unit></sizes><sizes><unit>4</unit>{}<nibbles>15</nibbles></sizes>",
            "<nibbles>1</nibbles>".repeat(96)
        );
        let ch = "<char><mt_code_value>0x0061</mt_code_value><typeface>3</typeface></char>";
        let doc = |count| {
            parse(&format!("<root><mtef><mtef_version>5</mtef_version><eqn_prefs>{sizes}</eqn_prefs><sub/><slot>{}</slot></mtef></root>",ch.repeat(count)),&limits).unwrap()
        };
        let one = doc(1);
        let eight = doc(8);
        limits.max_artifact_bytes = 512.try_into().unwrap();
        assert!(project(&one, &limits, false).is_ok());
        assert_eq!(
            project(&eight, &limits, false).unwrap_err().code(),
            "limit_exceeded"
        );
    }
}
