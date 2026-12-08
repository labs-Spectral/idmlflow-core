mod combine;
mod repair;
use super::{fontmaps::Maps, tree::*, *};
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

pub(super) struct Fuel(u64);
impl Fuel {
    pub fn new(l: &Limits) -> Self {
        Self(l.max_artifact_bytes.get())
    }
    fn charge(&mut self, bytes: usize) -> R<()> {
        self.0 = self.0.checked_sub(bytes as u64).ok_or_else(limit)?;
        Ok(())
    }
    fn copy_token(&mut self, original: &Node, name: &str, s: &str) -> R<Node> {
        self.charge(
            original
                .attrs
                .iter()
                .map(|(k, v)| k.len() + v.len() + 16)
                .sum::<usize>()
                + s.len()
                + 32,
        )?;
        let mut n = token(name, s);
        n.attrs = original.attrs.clone();
        Ok(n)
    }
}
fn element(n: &Node) -> bool {
    !n.name.starts_with(['#', '?'])
}
fn elements(n: &Node) -> usize {
    n.kids.iter().filter(|c| element(c)).count()
}
fn walk(n: &mut Node, f: &mut impl FnMut(&mut Node) -> R<()>) -> R<()> {
    for c in &mut n.kids {
        walk(c, f)?
    }
    f(n)
}
fn rewrite(n: &mut Node, f: &mut impl FnMut(Node) -> R<Vec<Node>>) -> R<()> {
    for mut c in std::mem::take(&mut n.kids) {
        rewrite(&mut c, f)?;
        n.kids.extend(f(c)?);
    }
    Ok(())
}
pub(super) fn map_fonts(n: &mut Node, maps: &Maps, fuel: &mut Fuel) -> R<()> {
    walk(n, &mut |n| {
        let position = n.attrs.get("font-position");
        let font = n.get("fontfamily");
        let default = n.attrs.contains_key("default-font")
            || matches!(
                font,
                "Times New Roman" | "Symbol" | "Courier New" | "MT Extra"
            );
        if n.kids.iter().any(|c| c.name == "#text") {
            let sym = if let Some(p) = position {
                maps.lookup(font, p)?
            } else {
                None
            };
            let original = n.string_value();
            let glyph = sym.filter(|s| !s.is_empty()).unwrap_or(&original);
            if glyph
                .chars()
                .any(|c| matches!(c as u32,192..=214|217..=246|249..=509))
            {
                let variant = if n.name == "mi" && original.chars().count() == 1 {
                    "italic"
                } else {
                    "normal"
                };
                n.attrs
                    .entry("mathvariant".into())
                    .or_insert_with(|| variant.into());
                n.name = "mtext".into();
            }
            fuel.charge(glyph.len() + 32)?;
            n.kids = vec![text(glyph)];
            if sym.filter(|s| !s.is_empty()).is_none()
                && let Some(p) = n.attrs.get("font-position")
            {
                n.kids.push(Node {
                    name: "#comment".into(),
                    value: format!("No font-map available, font-position: {p}"),
                    ..Default::default()
                });
            }
            n.attrs.remove("font-position");
        }
        n.attrs.remove("default-font");
        if default {
            n.attrs.remove("fontfamily");
        }
        Ok(())
    })
}
pub(super) fn whitespace(n: &mut Node, o: &MathOptions, fuel: &mut Fuel) -> R<()> {
    let space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{2000}'..='\u{200b}');
    rewrite(n, &mut |c| {
        if c.name == "#comment" {
            return Ok(vec![]);
        }
        if o.mml_space_handling != MathSpaceHandling::Mspace
            || !matches!(c.name.as_str(), "mi" | "mtext")
        {
            return Ok(vec![c]);
        }
        let s = c.scalar();
        if !s.contains(space) {
            return Ok(vec![c]);
        }
        let mut out = vec![];
        let mut start = 0;
        for (i, ch) in s.char_indices().filter(|(_, v)| space(*v)) {
            if i > start {
                out.push(fuel.copy_token(&c, "mtext", &s[start..i])?)
            }
            let width = match ch {
                '\u{2002}' | '\u{2004}' => &o.en_width,
                '\u{2003}' => &o.em_width,
                '\u{2009}' => &o.thin_width,
                '\u{200b}' => &o.zero_width,
                _ => &o.standard_width,
            };
            fuel.charge(width.len() + 32)?;
            out.push(el("mspace", vec![]).attr("width", width));
            start = i + ch.len_utf8();
        }
        if start < s.len() {
            out.push(fuel.copy_token(&c, "mtext", &s[start..])?)
        }
        Ok(out)
    })
}
pub(super) fn operators(n: &mut Node) -> R<()> {
    static OPERATORS: LazyLock<BTreeSet<&str>> = LazyLock::new(|| {
        include_str!("../../data/fontmaps/w3c-operators.txt")
            .lines()
            .collect()
    });
    walk(n, &mut |c| {
        if matches!(c.name.as_str(), "mi" | "mn") && OPERATORS.contains(c.scalar()) {
            c.name = "mo".into()
        }
        Ok(())
    })
}
pub(super) use combine::{combine, split};
pub(super) use repair::{cleanup, repair};
