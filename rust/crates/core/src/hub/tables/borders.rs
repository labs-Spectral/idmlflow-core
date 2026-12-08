use super::*;

const DIRECTIONS: [&str; 4] = ["Top", "Right", "Bottom", "Left"];
const CELL_DEFAULTS: [(&str, &str); 3] = [
    ("width", "0.5pt"),
    ("style", "solid"),
    ("color", "device-cmyk(0,0,0,1)"),
];
fn attr_number(attrs: &Attrs, key: &str, b: &mut Budget) -> Result<f64> {
    if let Some(v) = attrs.get(key) {
        b.charge(v.len())?;
        Ok(v.trim().parse().unwrap_or(f64::NAN))
    } else {
        Ok(f64::NAN)
    }
}

pub(super) fn fill(rule: &Attrs, pos: usize, b: &mut Budget) -> Result<Attrs> {
    let start = attr_number(rule, "idml2xml:StartRowFillCount", b)?;
    let end = attr_number(rule, "idml2xml:EndRowFillCount", b)?;
    let skip = attr_number(rule, "idml2xml:SkipFirstAlternatingFillRows", b)?;
    let p = pos as f64;
    let mut out = Attrs::new();
    let count = start + end;
    if count.is_finite() && count != 0. {
        let color = if p % count == 0. {
            rule.get("idml2xml:EndRowFillColor")
        } else if p <= start && p > skip {
            rule.get("idml2xml:StartRowFillColor")
        } else {
            None
        };
        if let Some(c) = color {
            put(&mut out, "css:background-color", c, b)?;
        }
    }
    Ok(out)
}

pub(super) fn catalog(catalog: &mut [HubRule], legacy: bool, b: &mut Budget) -> Result<()> {
    for r in catalog {
        if r.layout_type == "table" && !legacy {
            put(
                &mut r.properties.attributes,
                "css:border-collapse",
                "collapse",
                b,
            )?;
        }
        if r.layout_type != "cell" {
            continue;
        }
        for d in ["top", "right", "bottom", "left"] {
            let a = &mut r.properties.attributes;
            if a.get(&format!("css:border-{d}-width"))
                .is_some_and(|w| w == "0pt")
            {
                continue;
            }
            for (k, val) in CELL_DEFAULTS {
                let name = format!("css:border-{d}-{k}");
                if !a.contains_key(&name) {
                    put(a, &name, val, b)?;
                }
            }
        }
    }
    Ok(())
}

fn outer(v: &View, table_attrs: &Attrs, e: &mut CalsEntry, d: &str, b: &mut Budget) -> Result<()> {
    let cells = v.rules.matches(&e.attributes["role"], b)?;
    let tables = v.rules.matches(&table_attrs["role"], b)?;
    b.charge(cells.len().saturating_add(tables.len()).saturating_mul(3))?;
    let first = |indices: &[usize], key: &str| {
        indices
            .iter()
            .find_map(|&i| v.catalog[i].properties.attributes.get(key))
    };
    // The stylesheet reads original style rules in this pass. Defaults added to the
    // new cell rules become visible only in the following pass.
    for prop in ["width", "color", "style"] {
        let key = format!("css:border-{d}-{prop}");
        let value = e
            .attributes
            .get(&key)
            .or_else(|| first(cells, &key))
            .or_else(|| table_attrs.get(&key))
            .or_else(|| first(tables, &key))
            .map(String::as_str)
            .unwrap_or("");
        b.charge(96 + key.len() + value.len())?;
        let zero = prop == "width" && value == "0pt";
        e.attributes.insert(key, value.to_owned());
        if zero {
            break;
        }
    }
    Ok(())
}

fn zero(a: &Attrs, d: &str) -> bool {
    a.get(&format!("css:border-{d}-width"))
        .is_some_and(|s| s == "0pt")
        || a.get(&format!("css:border-{d}-color"))
            .is_some_and(|s| s == "transparent")
}

fn suppress(
    v: &View,
    e: &CalsEntry,
    other: &CalsEntry,
    dir: usize,
    b: &mut Budget,
) -> Result<bool> {
    b.charge(other.attributes["role"].len())?;
    let opp = (dir + 2) % 4;
    let ea = v.props(e.tagged_node.get() as usize);
    let oa = v.props(other.tagged_node.get() as usize);
    let ep = attr_number(
        ea,
        &format!("idml2xml:{}EdgeStrokePriority", DIRECTIONS[dir]),
        b,
    )?;
    let op = attr_number(
        oa,
        &format!("idml2xml:{}EdgeStrokePriority", DIRECTIONS[opp]),
        b,
    )?;
    let es = attr_number(ea, "idml2xml:AppliedCellStylePriority", b)?;
    let os = attr_number(oa, "idml2xml:AppliedCellStylePriority", b)?;
    let d = DIRECTIONS[dir].to_ascii_lowercase();
    let o = DIRECTIONS[opp].to_ascii_lowercase();
    Ok(ep >= op && es >= os && zero(&e.attributes, &d)
        || ep <= op && op >= os && zero(&other.attributes, &o)
        || ep == op
            && os > es
            && !v.legacy
            && v.rules
                .matches(&other.attributes["role"], b)?
                .iter()
                .any(|&i| zero(&v.catalog[i].properties.attributes, &o)))
}

pub(super) fn apply(v: &View, t: &mut CalsTable, total_rows: usize, b: &mut Budget) -> Result<()> {
    let mut preceding = 0;
    let last_section = t.sections.len() - 1;
    for (section, s) in t.sections.iter_mut().enumerate() {
        let last_row = s.rows.len().saturating_sub(1);
        for (idx, row) in s.rows.iter_mut().enumerate() {
            for e in &mut row.entries {
                b.charge(128)?;
                for (enabled, d) in [
                    (e.columns.0 == 1, "left"),
                    (e.columns.1 == t.columns.len() as u64, "right"),
                    (section == 0 && idx == 0, "top"),
                    (
                        section == last_section && idx == last_row
                            || e.rowspan > 1 && preceding as u64 + e.rowspan == total_rows as u64,
                        "bottom",
                    ),
                ] {
                    if enabled {
                        outer(v, &t.attributes, e, d, b)?;
                    }
                }
            }
            preceding += 1;
        }
        // Apply the simultaneous comparisons against the *previous* pass's attributes.
        let mut edits = vec![];
        for (r, row) in s.rows.iter().enumerate() {
            for (c, e) in row.entries.iter().enumerate() {
                let props = v.props(e.tagged_node.get() as usize);
                if !props.contains_key("idml2xml:AppliedCellStylePriority") {
                    continue;
                }
                for (dir, name) in DIRECTIONS.iter().enumerate() {
                    if !props.contains_key(&format!("idml2xml:{name}EdgeStrokePriority")) {
                        continue;
                    }
                    let adjacent: &[CalsEntry] = match dir {
                        0 => r
                            .checked_sub(1)
                            .map(|n| s.rows[n].entries.as_slice())
                            .unwrap_or(&[]),
                        2 => s
                            .rows
                            .get(r + 1)
                            .map(|r| r.entries.as_slice())
                            .unwrap_or(&[]),
                        1 => row.entries.get(c + 1..c + 2).unwrap_or(&[]),
                        _ => c.checked_sub(1).map(|n| &row.entries[n..c]).unwrap_or(&[]),
                    };
                    b.charge(adjacent.len())?;
                    for other in adjacent {
                        if dir % 2 == 0
                            && (other.columns.1 < e.columns.0 || e.columns.1 < other.columns.0)
                        {
                            continue;
                        }
                        if suppress(v, e, other, dir, b)? {
                            b.charge(32)?;
                            edits.push((r, c, dir));
                            break;
                        }
                    }
                }
            }
        }
        for row in &mut s.rows {
            for e in &mut row.entries {
                cleanup(v, &mut e.attributes, b)?;
            }
        }
        for (r, c, d) in edits {
            put(
                &mut s.rows[r].entries[c].attributes,
                &format!("css:border-{}-width", DIRECTIONS[d].to_ascii_lowercase()),
                "0pt",
                b,
            )?;
        }
    }
    cleanup(v, &mut t.attributes, b)
}

// Cleanup sees the default cell edges from the preceding pass.
fn effective_value<'a>(rule: &'a HubRule, key: &str) -> Option<&'a str> {
    let attrs = &rule.properties.attributes;
    if let Some(value) = attrs.get(key) {
        return Some(value);
    }
    if rule.layout_type != "cell" {
        return None;
    }
    let (direction, prop) = key.strip_prefix("css:border-")?.split_once('-')?;
    if !["top", "right", "bottom", "left"].contains(&direction)
        || attrs
            .get(&format!("css:border-{direction}-width"))
            .is_some_and(|s| s == "0pt")
    {
        return None;
    }
    CELL_DEFAULTS
        .iter()
        .find_map(|&(key, value)| (prop == key).then_some(value))
}
fn cleanup(v: &View, attrs: &mut Attrs, b: &mut Budget) -> Result<()> {
    // Legacy dbk:style is outside css-rule-by-name.
    if v.legacy {
        return Ok(());
    }
    let rules = v.rules.matches(&attrs["role"], b)?;
    if !rules.is_empty() {
        let compare_bytes = attrs
            .iter()
            .map(|(k, v)| k.len() + v.len() + 1)
            .sum::<usize>();
        b.charge(compare_bytes.saturating_mul(rules.len()))?;
        attrs.retain(|key, value| {
            !(key.starts_with("css:") || key == "xml:lang")
                || !rules
                    .iter()
                    .any(|&i| effective_value(&v.catalog[i], key) == Some(value.as_str()))
        });
    }
    Ok(())
}
