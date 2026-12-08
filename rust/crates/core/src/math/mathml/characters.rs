use super::*;

impl Projection<'_> {
    fn preference_digits(&mut self, n: &Node) -> R<String> {
        // The final nibble terminates the number. Reserve an extra byte for a percent suffix.
        let count = n.children("nibbles").count().saturating_sub(1);
        let length = n
            .children("nibbles")
            .take(count)
            .map(|n| n.scalar().len())
            .sum::<usize>();
        self.charge(length + 1)?;
        let mut digits = String::with_capacity(length + 1);
        for nibble in n.children("nibbles").take(count) {
            digits.push_str(nibble.scalar());
        }
        Ok(digits)
    }
    pub(super) fn read_sizes(&mut self, prefs: &Node) -> R<()> {
        let mut sizes = prefs.children("sizes");
        let full = if let Some(n) = sizes.next() {
            self.preference_digits(n)?
                .parse::<f64>()
                .unwrap_or(f64::NAN)
        } else {
            f64::NAN
        };
        for (i, s) in sizes.take(6).enumerate() {
            let mut digits = self.preference_digits(s)?;
            match s.field("unit") {
                "4" => {
                    digits.push('%');
                    self.sizes[i + 1] = digits;
                }
                "2" => {
                    self.sizes[i + 1] = format!(
                        "{}%",
                        100.0 * digits.parse::<f64>().unwrap_or(f64::NAN) / full
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn mathsize(&mut self, n: &Node) -> R<Option<String>> {
        let Some(parent) = self.parent.get(&n.id).copied() else {
            return Ok(None);
        };
        let grand = self.parent.get(&parent.id).copied();
        let tmpl = if parent.name == "tmpl" {
            Some(parent)
        } else {
            grand.filter(|n| n.name == "tmpl")
        };
        if let Some(t) = tmpl {
            let s = t.field("selector");
            let slots = t
                .kids
                .iter()
                .take_while(|c| c.id != parent.id)
                .filter(|c| matches!(c.name.as_str(), "slot" | "pile"))
                .count();
            if t.id == parent.id
                || matches!(s, "tmLIM" | "tmARROW" | "tmSUB" | "tmSUP" | "tmSUBSUP")
                || slots
                    >= if matches!(s, "tmDIRAC" | "tmLDIV" | "tmFRACT") {
                        2
                    } else {
                        1
                    }
            {
                return Ok(None);
            }
        }
        if self.version3 && (1..=12).contains(&n.field("typeface").parse::<i32>().unwrap_or(0)) {
            let mut a = Some(parent);
            while let Some(v) = a {
                if v.name == "tmpl" && matches!(v.field("selector"), "tmSUB" | "tmSUP" | "tmSUBSUP")
                {
                    return Ok(None);
                }
                a = self.parent.get(&v.id).copied();
            }
        }
        let size = self.size_before.get(&n.id);
        Ok(Some(match size.map(|s| s.name.as_str()) {
            Some(marker @ ("sub" | "sub2" | "sym")) => {
                let i = match marker {
                    "sub" => 1,
                    "sub2" => 2,
                    _ => 3,
                };
                self.charge(self.sizes[i].len())?;
                self.sizes[i].clone()
            }
            Some("size") => {
                let s = size.unwrap();
                let point = s.field("point_size");
                if !point.is_empty() {
                    format!(
                        "{}%",
                        (-point.parse::<f64>().unwrap_or(0.) / 32. * 100. / 12.).floor()
                    )
                } else {
                    let l = s.field("lsize").parse::<usize>().unwrap_or(0);
                    let rel = if l == 0 {
                        100.
                    } else {
                        self.sizes
                            .get(l - 1)
                            .and_then(|v| v.trim_end_matches('%').parse().ok())
                            .unwrap_or(f64::NAN)
                    };
                    format!(
                        "{}%",
                        ((12. * rel / 100. + s.field("dsize").parse::<f64>().unwrap_or(0.)) * 100.
                            / 12.)
                            .floor()
                    )
                }
            }
            _ => "100%".into(),
        }))
    }
    pub(super) fn character(&mut self, n: &Node) -> R<Vec<Node>> {
        let face = n.field("typeface").parse::<usize>().unwrap_or(0);
        let code = n.field("mt_code_value").strip_prefix("0x").unwrap_or("");
        let cp = u32::from_str_radix(code, 16).map_err(|_| invalid("Invalid MTCode"))?;
        let mut glyph = char::from_u32(cp)
            .filter(|c| {
                matches!(c, '\t' | '\r' | '\n')
                    || (*c >= ' ' && !matches!(*c, '\u{fffe}' | '\u{ffff}'))
            })
            .ok_or_else(|| invalid("MTCode is not an XML character"))?;
        if face == 11 && cp == 0xE98F {
            return with_embellishments(token("mo", "•"), n);
        }
        if face == 23 && cp == 0xEF00 {
            return with_embellishments(el("malignmark", vec![]).attr("edge", "left"), n);
        }
        if face == 22
            && let Some(c) = fence_char(cp, glyph)
        {
            return Ok(vec![token("mo", &c.to_string())]);
        }
        let mut node = el(
            if n.field("variation") == "textmode" || face == 24 {
                "mtext"
            } else {
                "mi"
            },
            vec![],
        );
        if (1..=12).contains(&face) {
            node.name = match face {
                _ if n.field("variation") == "textmode" => "mtext",
                6 => "mo",
                2 | 8 => "mn",
                1 | 11 | 12 => "mtext",
                _ => "mi",
            }
            .into();
            let (font, variant) = if self.version3 {
                (
                    if matches!(face, 4..=6) { "Symbol" } else { "" },
                    match face {
                        3 | 4 => "italic",
                        7 => "bold",
                        _ => "normal",
                    },
                )
            } else {
                let style = self.prefs.get(face - 1).copied();
                let font = style
                    .and_then(|s| s.field("font_def").parse::<usize>().ok())
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| self.fonts.get(i))
                    .map_or("", |f| f.field("font_name"));
                (
                    font,
                    match style.map(|s| s.field("font_style")) {
                        Some("0") => "normal",
                        Some("1") => "bold",
                        Some("2") => "italic",
                        Some("3") => "bold-italic",
                        _ => "",
                    },
                )
            };
            self.charge(font.len())?;
            node = node
                .attr("mathvariant", variant)
                .attr("fontfamily", font)
                .attr("default-font", "");
        } else if face >= 128 {
            let (name, style) = if self.version3 {
                let f = self.legacy_fonts.iter().find(|f| {
                    (384 - f.field("typeface").parse::<usize>().unwrap_or(0)) % 256 == face
                });
                (
                    f.map_or("", |f| f.field("name")),
                    f.map_or("", |f| f.field("style")),
                )
            } else {
                let s = self.styles.get(255 - face);
                let f = s
                    .and_then(|s| s.field("font_def_index").parse::<usize>().ok())
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| self.fonts.get(i));
                (
                    f.map_or("", |f| f.field("font_name")),
                    s.map_or("", |s| s.field("char_style")),
                )
            };
            self.charge(name.len())?;
            node = node.attr("fontfamily", name);
            if let Some(v) = match style {
                "0" => Some("normal"),
                "1" => Some("bold"),
                "3" => Some("bold-italic"),
                _ => None,
            } {
                node = node.attr("mathvariant", v)
            }
        }
        if n.field("options").parse::<i32>().unwrap_or(0) & 2 != 0 {
            node = node.attr("start-function", "")
        }
        if let Ok(pos) = n.field("font_position").parse::<u16>() {
            node = node.attr("font-position", &format!("{pos:04X}"))
        }
        if let Some(size) = self.mathsize(n)? {
            node.attrs.insert("mathsize".into(), size);
        }
        if face == 23 && cp == 9 {
            glyph = '\u{2003}';
            node.name = "mtext".into();
        } else if Maps::mtcode(code) {
            node = node
                .attr("fontfamily", "MathType MTCode")
                .attr("font-position", code)
                .attr("default-font", "")
        }
        node.kids.push(text(&glyph.to_string()));
        with_embellishments(node, n)
    }
}
// fence.xsl follows embellishment.xsl at the same priority; its recognized fences are terminal.
fn with_embellishments(mut node: Node, n: &Node) -> R<Vec<Node>> {
    for (depth, emb) in n.children("embell").enumerate() {
        if depth as u64 >= MAX_TREE_DEPTH / 2 {
            return Err(limit());
        }
        let Some(wrapped) = embellish(node, emb.field("embell")) else {
            return Ok(vec![]);
        };
        node = wrapped;
    }
    Ok(vec![node])
}
fn fence_char(cp: u32, raw: char) -> Option<char> {
    Some(match cp {
        0xEC07 | 0xEC08 => '|',
        0xEC09 | 0xEC0A => '‖',
        0xEC0C => '⎵',
        0xEC0D => '⎴',
        0xF8EE => '⌈',
        0xF8F0 => '⌊',
        0xF8F9 => '⌉',
        0xF8FB => '⌋',
        0x28 | 0x29 | 0x5B | 0x5D | 0x7B | 0x7D | 0x2329 | 0x232A | 0x301A | 0x301B | 0xFE37
        | 0xFE38 => raw,
        _ => return None,
    })
}
fn embellish(base: Node, kind: &str) -> Option<Node> {
    let strike = match kind {
        "embNOT" | "embUP_BAR" => "updiagonalstrike",
        "embX_BARS" => "updiagonalstrike downdiagonalstrike",
        "embMBAR" => "horizontalstrike",
        "embDOWN_BAR" => "downdiagonalstrike",
        _ => "",
    };
    if !strike.is_empty() {
        return Some(el("menclose", vec![base]).attr("notation", strike));
    }
    let glyph = match kind {
        "emb1DOT" | "embU_1DOT" => "˙",
        "emb2DOT" | "embU_2DOT" => "¨",
        "emb3DOT" | "embU_3DOT" => "⃛",
        "emb4DOT" | "embU_4DOT" => "⃜",
        "emb1PRIME" => "′",
        "emb2PRIME" => "″",
        "emb3PRIME" => "‴",
        "embBPRIME" => "‵",
        "embTILDE" | "embU_TILDE" => "˜",
        "embHAT" => "^",
        "embRARROW" | "embU_RARROW" => "→",
        "embLARROW" | "embU_LARROW" => "←",
        "embBARROW" | "embU_BARROW" => "↔",
        "embR1ARROW" | "embU_R1ARROW" => "⇀",
        "embL1ARROW" => "↼",
        "embU_L1ARROW" => "↽",
        "embOBAR" => "¯",
        "embU_BAR" => "_",
        "embFROWN" | "embU_FROWN" => "⌢",
        "embSMILE" | "embU_SMILE" => "⌣",
        _ => return None,
    };
    let op = token("mo", glyph);
    Some(if kind == "embBPRIME" {
        el(
            "mmultiscripts",
            vec![base, el("mprescripts", vec![]), el("none", vec![]), op],
        )
    } else if kind.ends_with("PRIME") {
        el("msup", vec![base, op])
    } else if kind.starts_with("embU_") {
        let mut u = el("munder", vec![base, op]);
        if matches!(
            kind,
            "embU_TILDE" | "embU_BAR" | "embU_FROWN" | "embU_SMILE"
        ) {
            u = u.attr("accentunder", "true")
        }
        u
    } else {
        el("mover", vec![base, op]).attr("accent", "true")
    })
}
