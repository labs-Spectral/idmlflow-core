use super::*;

fn has(n: &Node, v: &str) -> bool {
    n.children("variation").any(|c| c.scalar() == v)
}
fn joined<const N: usize>(items: [Vec<Node>; N]) -> Vec<Node> {
    items.into_iter().flatten().collect()
}
impl Projection<'_> {
    // slot[i] | pile[i] and (slot|pile)[i] are distinct XPath selections.
    fn each_slot(&mut self, n: &Node, pos: usize) -> R<Vec<Node>> {
        let mut s = n
            .children("slot")
            .nth(pos - 1)
            .into_iter()
            .chain(n.children("pile").nth(pos - 1))
            .collect::<Vec<_>>();
        s.sort_by_key(|c| c.id);
        let mut result = vec![];
        for c in s {
            result.extend(self.node(c)?)
        }
        Ok(result)
    }
    fn operand(&mut self, n: &Node, pos: usize, names: &[&str]) -> R<Vec<Node>> {
        n.kids
            .iter()
            .filter(|c| names.contains(&c.name.as_str()))
            .nth(pos - 1)
            .map_or(Ok(vec![]), |c| self.node(c))
    }
    pub(super) fn template(&mut self, n: &Node) -> R<Vec<Node>> {
        let sel = n.field("selector");
        let v = |s| has(n, s);
        let slot = |ctx: &mut Self, i| ctx.each_slot(n, i);
        let arg = |ctx: &mut Self, i| ctx.operand(n, i, &["slot", "pile"]);
        let op = |ctx: &mut Self, i| ctx.operand(n, i, &["slot", "pile", "char"]);
        let node = match sel {
            "tmFRACT" => {
                let slash = v("tvFR_SLASH");
                let small = v("tvFR_SMALL");
                let mut a = slot(self, 1)?;
                if slash && v("tvFR_BASE") && !small {
                    a.push(token("mo", "/"));
                    a.extend(slot(self, 2)?);
                    el("mrow", a)
                } else {
                    a.extend(slot(self, 2)?);
                    let mut f = el("mfrac", a);
                    if slash {
                        f = f.attr("bevelled", "true")
                    }
                    if small {
                        el("mstyle", vec![f]).attr("scriptlevel", "+1")
                    } else {
                        f
                    }
                }
            }
            "tmROOT" if v("tvROOT_NTH") => el("mroot", joined([slot(self, 1)?, slot(self, 2)?])),
            "tmROOT" if v("tvROOT_SQ") => el("msqrt", slot(self, 1)?),
            "tmSUB" | "tmSUP" | "tmSUBSUP" if v("tvSU_PRECEDES") => el(
                "mmultiscripts",
                joined([
                    vec![el("mprescripts", vec![])],
                    slot(self, 1)?,
                    slot(self, 2)?,
                ]),
            ),
            "tmSUP" => el("msup", slot(self, 2)?),
            "tmSUB" => el("msub", slot(self, 1)?),
            "tmSUBSUP" => el("msubsup", joined([slot(self, 1)?, slot(self, 2)?])),
            "tmLIM" => el(
                "munderover",
                joined([slot(self, 1)?, slot(self, 2)?, slot(self, 3)?]),
            ),
            "tmSUM" | "tmINTEG" | "tmINTOP" | "tmSUMOP" => {
                let mut operator = op(self, 4)?;
                if sel == "tmINTEG" {
                    let label = n
                        .kids
                        .iter()
                        .filter(|c| matches!(c.name.as_str(), "slot" | "pile" | "char"))
                        .nth(3)
                        .map_or("", |n| n.field("mt_code_value"));
                    let code = match label {
                        "0xEE00" => 8755,
                        "0xEE01" => 8754,
                        _ if v("tvINT_LOOP") => 8750,
                        _ => {
                            let chars = operator.iter().map(Node::string_value).collect::<String>();
                            let mut iter = chars.chars();
                            let value =
                                iter.next()
                                    .filter(|_| iter.next().is_none())
                                    .ok_or_else(|| {
                                        invalid("Integral requires a single operator code point")
                                    })?;
                            value as u32
                        }
                    };
                    let count = if v("tvINT_3") {
                        3
                    } else if v("tvINT_2") {
                        2
                    } else {
                        1
                    };
                    let c = char::from_u32(code + count - 1)
                        .ok_or_else(|| invalid("Invalid integral operator"))?;
                    let mut base = token("mo", &c.to_string());
                    if v("tvINT_EXPAND") {
                        base = base.attr("stretchy", "true")
                    }
                    if let Some(o) = operator.into_iter().next() {
                        base.attrs.extend(
                            o.attrs.into_iter().filter(|(k, _)| {
                                !matches!(k.as_str(), "stretchy" | "font-position")
                            }),
                        );
                    }
                    operator = vec![base];
                }
                if matches!(sel, "tmINTOP" | "tmSUMOP") {
                    operator = vec![
                        el("mstyle", operator)
                            .attr("displaystyle", "true")
                            .attr("mathsize", "140%"),
                    ];
                }
                let under = sel == "tmSUMOP" || (sel != "tmINTOP" && v("tvBO_SUM"));
                let wrapped = el(
                    if under { "munderover" } else { "msubsup" },
                    joined([operator, op(self, 2)?, op(self, 3)?]),
                );
                if sel == "tmSUMOP" {
                    wrapped
                } else {
                    let group = joined([vec![wrapped], op(self, 1)?]);
                    if sel == "tmINTOP" {
                        return Ok(group);
                    }
                    el(
                        "mstyle",
                        if sel == "tmINTEG" {
                            vec![el("mrow", group)]
                        } else {
                            group
                        },
                    )
                    .attr("displaystyle", "true")
                }
            }
            "tmPROD" | "tmCOPROD" | "tmUNION" | "tmINTER" => {
                let glyph = match sel {
                    "tmPROD" => "∏",
                    "tmCOPROD" => "∐",
                    "tmUNION" => "⋃",
                    _ => "⋂",
                };
                let operator = token("mo", glyph);
                let lower = v("tvBO_LOWER");
                let upper = v("tvBO_UPPER");
                let sum = v("tvBO_SUM");
                let kind = if sel == "tmCOPROD" && !upper {
                    if !lower {
                        ""
                    } else if sum {
                        "munder"
                    } else {
                        "msub"
                    }
                } else if !sum {
                    "msubsup"
                } else if sel == "tmPROD" && !upper {
                    if lower { "munder" } else { "" }
                } else {
                    "munderover"
                };
                let base = if kind.is_empty() {
                    operator
                } else {
                    let mut args = vec![operator];
                    args.extend(slot(self, 2)?);
                    if matches!(kind, "msubsup" | "munderover") {
                        args.extend(slot(self, 3)?)
                    }
                    el(kind, args)
                };
                el("mstyle", joined([vec![base], slot(self, 1)?])).attr("displaystyle", "true")
            }
            "tmLDIV" => {
                let inside = el("menclose", arg(self, 1)?).attr("notation", "longdiv");
                if v("tvLD_UPPER") {
                    let row = |kids| el("mtr", vec![el("mtd", kids).attr("columnalign", "right")]);
                    el("mtable", vec![row(arg(self, 2)?), row(vec![inside])])
                } else {
                    inside
                }
            }
            "tmBOX" => {
                let t = v("tvBX_TOP");
                let b = v("tvBX_BOTTOM");
                let l = v("tvBX_LEFT");
                let r = v("tvBX_RIGHT");
                let style = match (t, b, l, r) {
                    (true, true, true, true) => "box",
                    (_, true, _, true) => "bottom right",
                    (_, true, true, _) => "bottom left",
                    (true, _, _, true) => "actuarial",
                    (true, _, true, _) => "top left",
                    _ => return Ok(vec![]),
                };
                el("menclose", slot(self, 1)?).attr("notation", style)
            }
            "tmSTRIKE" => {
                let k = match (v("tvST_HORIZ"), v("tvST_UP"), v("tvST_DOWN")) {
                    (true, false, false) => "horizontalstrike",
                    (false, true, false) => "updiagonalstrike",
                    (false, false, true) => "downdiagonalstrike",
                    _ => "updiagonalstrike downdiagonalstrike",
                };
                el("menclose", arg(self, 1)?).attr("notation", k)
            }
            "tmTILDE" | "tmARC" | "tmHAT" | "tmJSTATUS" | "tmOBAR" | "tmUBAR" | "tmVEC" => {
                let under = sel == "tmUBAR" || v("tvVE_UNDER");
                let glyph = match sel {
                    "tmTILDE" => "˜",
                    "tmARC" => "⌢",
                    "tmHAT" => "^",
                    "tmJSTATUS" => "︹",
                    "tmOBAR" => "¯",
                    "tmUBAR" => "_",
                    _ if v("tvVE_HARPOON") => {
                        if under {
                            "⇁"
                        } else {
                            "⇀"
                        }
                    }
                    _ if v("tvVE_LEFT") => {
                        if v("tvVE_RIGHT") {
                            "↔"
                        } else {
                            "←"
                        }
                    }
                    _ => "→",
                };
                let wrap = |mut kids: Vec<Node>| {
                    kids.push(token("mo", glyph).attr("stretchy", "true"));
                    el(if under { "munder" } else { "mover" }, kids)
                        .attr(if under { "accentunder" } else { "accent" }, "true")
                };
                let one = wrap(arg(self, 1)?);
                if matches!(sel, "tmOBAR" | "tmUBAR") && v("tvBAR_DOUBLE") {
                    wrap(vec![one])
                } else {
                    one
                }
            }
            "tmARROW" => self.arrow(n)?,
            "tmHBRACE" | "tmHBRACK" => {
                let k = if v("tvHB_TOP") { "mover" } else { "munder" };
                let mut first = arg(self, 1)?;
                let mut o = self
                    .operand(n, 1, &["char"])?
                    .into_iter()
                    .next()
                    .ok_or_else(|| invalid("Missing horizontal fence operator"))?;
                o = o.attr("stretchy", "true");
                first.push(o);
                el(k, joined([vec![el(k, first)], arg(self, 2)?]))
            }
            "tmDIRAC" | "tmPAREN" | "tmBRACK" | "tmBRACE" | "tmANGLE" | "tmBAR" | "tmDBAR"
            | "tmFLOOR" | "tmCEILING" | "tmINTERVAL" | "tmOBRACK" => {
                let dirac = sel == "tmDIRAC";
                let edge = |c| {
                    n.children("variation").any(|v| {
                        let s = v.scalar().split_once('_').map_or("", |(_, s)| s);
                        s.starts_with(c) || matches!(s.as_bytes().get(2), Some(b'L' | b'R'))
                    })
                };
                let left = if dirac { v("tvDI_LEFT") } else { edge('L') };
                let right = if dirac { v("tvDI_RIGHT") } else { edge('R') };
                let mut glyph = |i| -> R<String> {
                    Ok(self
                        .operand(n, i, &["char"])?
                        .iter()
                        .map(Node::string_value)
                        .collect())
                };
                let open = if left { glyph(1)? } else { String::new() };
                let sep = if dirac {
                    glyph(if left { 2 } else { 1 })?
                } else {
                    String::new()
                };
                let close = if right {
                    glyph(usize::from(left) + usize::from(dirac) + 1)?
                } else {
                    String::new()
                };
                let mut body = arg(self, 1)?;
                if dirac {
                    body.extend(arg(self, 2)?)
                }
                el("mfenced", body)
                    .attr("open", &open)
                    .attr("close", &close)
                    .attr("separators", &sep)
            }
            _ => {
                if self.debug {
                    self.charge(128)?;
                    self.messages
                        .push(("unmatched_mtef_element", "Unmatched Element: tmpl".into()));
                }
                return Ok(vec![]);
            }
        };
        Ok(vec![node])
    }
    fn arrow(&mut self, n: &Node) -> R<Node> {
        let v = |s| has(n, s);
        let harpoon = v("tvAR_HARPOON");
        let pair = harpoon || v("tvAR_DOUBLE");
        let both = v("tvAR_TOPBOTTOM") && !v("tvAR_BOTTOM");
        let below = v("tvAR_BOTTOM");
        let large = v("tvAR_LOS");
        let small = v("tvAR_SOL");
        let simple = if harpoon {
            "⇌"
        } else if pair {
            "⇄"
        } else if v("tvAR_LEFT") {
            if v("tvAR_RIGHT") { "↔" } else { "←" }
        } else {
            "→"
        };
        let mut base = token("mo", simple);
        let mut under_args = if both || below {
            self.each_slot(n, 2)?
        } else {
            vec![]
        };
        let mut accent = false;
        if pair && (large || small) {
            let style = |s, k| el("mstyle", vec![token("mo", s)]).attr("scriptlevel", k);
            let big = style(
                if harpoon { "⇀" } else { "→" },
                if large { "-1" } else { "+1" },
            );
            let little = style(
                if harpoon { "↽" } else { "←" },
                if large { "+1" } else { "-1" },
            );
            if both {
                base = big;
                under_args = vec![el("munder", joined([vec![little], under_args]))];
                accent = true
            } else {
                base = el("munder", vec![big, little]).attr("accentunder", "true")
            }
        }
        let mut kids = vec![base];
        kids.extend(under_args);
        if !below {
            kids.extend(self.each_slot(n, 1)?)
        }
        let out = el(
            if both {
                "munderover"
            } else if below {
                "munder"
            } else {
                "mover"
            },
            kids,
        );
        Ok(if accent {
            out.attr("accentunder", "true")
        } else {
            out
        })
    }
}
