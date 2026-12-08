//! Historical identifier phrases consume effective property instructions before CSS cleanup.
use super::*;
#[derive(Default)]
pub(super) struct Counters {
    sequence: usize,
    families: BTreeMap<String, BTreeMap<u32, (u64, usize, u64)>>,
}
impl Counters {
    pub(super) fn write(
        &mut self,
        local: &Attrs,
        style: Option<&Attrs>,
        chapter: Option<&str>,
        w: &mut Writer,
        b: &mut Budget,
    ) -> Result<()> {
        let get = |k: &str| {
            local
                .get(k)
                .or_else(|| style.and_then(|s| s.get(k)))
                .map(String::as_str)
        };
        let kind = get("css:list-style-type").unwrap_or("");
        if get("css:display") != Some("list-item")
            || !matches!(
                kind,
                "decimal" | "lower-alpha" | "upper-alpha" | "lower-roman" | "upper-roman"
            )
        {
            return Ok(());
        }
        let family = get("hub:numbering-family").unwrap_or("");
        let level = get("hub:numbering-level")
            .unwrap_or("1")
            .parse()
            .map_err(|_| invalid("Invalid Hub numbering level"))?;
        let picture = get("hub:numbering-picture-string").unwrap_or("");
        b.charge(128 + family.len() + picture.len())?;
        let history = self.families.entry(family.into()).or_default();
        let prior = history.get(&level).copied();
        let level_trigger = get("hub:restart-at-upper-level")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let restart = prior.is_none()
            || get("hub:numbering-continue") != Some("true")
            || get("hub:restart") == Some("true")
                && history.range(..level).any(|(&higher, &(_, pos, _))| {
                    (level_trigger == 0 || higher == level_trigger)
                        && prior.is_some_and(|(_, last, _)| pos > last)
                });
        let number = if restart
            || local
                .get("hub:numbering-starts-at")
                .is_some_and(|s| !s.is_empty())
        {
            get("hub:numbering-starts-at")
                .filter(|s| !s.is_empty())
                .unwrap_or("1")
                .parse()
                .map_err(|_| invalid("Invalid Hub numbering start"))?
        } else {
            prior
                .unwrap()
                .0
                .checked_add(1)
                .ok_or_else(|| invalid("Hub numbering overflow"))?
        };
        let upper = if let Some(v) = local
            .get("hub:numbering-starts-at")
            .filter(|s| !s.is_empty())
        {
            v.parse()
                .map_err(|_| invalid("Invalid Hub numbering start"))?
        } else if restart {
            1
        } else {
            prior
                .unwrap()
                .2
                .checked_add(1)
                .ok_or_else(|| invalid("Hub numbering overflow"))?
        };
        history.insert(level, (number, self.sequence, upper));
        self.sequence += 1;
        if picture.is_empty() {
            return Ok(());
        }
        w.raw("<phrase role=\"hub:identifier\">")?;
        let mut stripped = picture;
        if let Some((prefix, _)) = picture.split_once('^') {
            let open_paren = prefix.strip_prefix('(').is_some_and(|tail| {
                let n = tail.strip_suffix('.').unwrap_or(tail);
                n.is_empty() || n.len() == 1 && n.as_bytes()[0].is_ascii_digit()
            });
            if !open_paren {
                w.text(prefix)?;
                stripped = &picture[prefix.len()..];
            }
        }
        // X053 gathers higher levels and chapter contributions before formatting the current counter.
        if level != 1 || stripped.contains("^H") {
            for token in stripped.split('^') {
                if token.contains("H.") {
                    w.text(chapter.unwrap_or(""))?;
                    w.raw(".")?;
                }
                let digits: String = token.chars().filter(char::is_ascii_digit).collect();
                if !digits.is_empty() {
                    let parent = digits
                        .parse::<u32>()
                        .ok()
                        .and_then(|i| history.get(&i))
                        .map_or(1, |v| v.2);
                    w.text(&parent.to_string())?;
                    w.raw(".")?;
                }
            }
        }
        if stripped.contains("^#") {
            let mut units = stripped.chars().peekable();
            while let Some(c) = units.next() {
                if c == '^' {
                    match units.peek().copied() {
                        Some('#') => {
                            units.next();
                            w.text(&crate::numbering::format_number(number, kind))?;
                            continue;
                        }
                        Some(v) if v.is_ascii_digit() || "tm><=pJBeH|/.".contains(v) => {
                            units.next();
                            if units.peek() == Some(&'.') {
                                units.next();
                            }
                            continue;
                        }
                        _ => (),
                    }
                }
                w.text(c.encode_utf8(&mut [0; 4]))?;
            }
        }
        w.close("phrase")
    }
}
