use super::{tree::*, *};
use std::collections::BTreeMap;
use std::sync::OnceLock;

type Glyphs = BTreeMap<String, Option<String>>;
type Tables = BTreeMap<String, Glyphs>;
fn insert(map: &mut Glyphs, key: String, value: String) {
    map.entry(key)
        .and_modify(|e| *e = None)
        .or_insert(Some(value));
}
fn builtins() -> &'static Tables {
    static DATA: OnceLock<Tables> = OnceLock::new();
    DATA.get_or_init(|| {
        let entries: Vec<[String; 3]> =
            serde_json::from_str(include_str!("../../data/fontmaps/symbols.json"))
                .expect("pinned symbol data");
        let mut maps = Tables::new();
        for [name, position, glyph] in entries {
            insert(maps.entry(name).or_default(), position, glyph)
        }
        maps
    })
}
pub(super) struct Maps(Tables);
impl Maps {
    pub fn new(extra: &[FontMap], limits: &Limits) -> R<Self> {
        let mut maps = Tables::new();
        let mut left = limits.max_artifact_bytes.get();
        for f in extra {
            left = left
                .checked_sub((f.xml.len() + f.uri.len() + 64) as u64)
                .ok_or_else(limit)?;
            let r = parse(&f.xml, limits)?;
            if r.name != "symbols" {
                continue;
            }
            let name = r.attrs.get("mathtype-name").cloned().unwrap_or_else(|| {
                let stem = f.uri.rsplit('/').next().unwrap_or("").strip_suffix(".xml");
                if let Some(name) = stem.filter(|s| !s.contains('.') && f.uri.contains('/')) {
                    name.replace('_', " ")
                } else {
                    f.uri.replace('_', " ")
                }
            });
            let mut map = Glyphs::new();
            r.visit(&mut |n| {
                if n.name == "symbol"
                    && let (Some(k), Some(v)) = (n.attrs.get("number"), n.attrs.get("char"))
                {
                    insert(&mut map, k.to_ascii_lowercase(), v.clone())
                }
            });
            maps.insert(name, map);
        }
        Ok(Self(maps))
    }
    pub fn mtcode(key: &str) -> bool {
        builtins()
            .get("MathType MTCode")
            .is_some_and(|m| m.contains_key(&key.to_ascii_lowercase()))
    }
    pub fn lookup(&self, font: &str, key: &str) -> R<Option<&str>> {
        let Some(g) = self
            .0
            .get(font)
            .or_else(|| builtins().get(font))
            .and_then(|t| t.get(&key.to_ascii_lowercase()))
        else {
            return Ok(None);
        };
        g.as_deref()
            .map(Some)
            .ok_or_else(|| invalid("Multiple matching font-map glyphs"))
    }
}
