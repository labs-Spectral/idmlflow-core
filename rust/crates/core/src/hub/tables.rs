//! CALS view over physical tables and their selected tagged placements. Content roots and
//! exclusions address the tagged arena so references, nested blocks and boundaries survive.
use super::*;
use serde::Serialize;

mod borders;
mod epub;

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalsTable {
    pub source: SafeInteger,
    pub tagged_node: SafeInteger,
    pub attributes: Attrs,
    pub cols: Option<SafeInteger>,
    pub columns: Vec<CalsColumn>,
    pub sections: Vec<CalsSection>,
    /// The first filename match emits an alt even if its second match yields no media children.
    pub has_alternative: bool,
    /// References only. The resource phase determines availability and conversion.
    pub alternative_files: Vec<CalsFileReference>,
    pub alternative_spans: Vec<SafeInteger>,
    pub suppressed_spans: Vec<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct CalsFileReference {
    pub fileref: String,
    pub fragments: Vec<FileRefFragment>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRefFragment {
    pub source: SafeInteger,
    pub tagged_text: SafeInteger,
    /// Half-open UTF-8 byte range within the selected tagged text leaf, whose
    /// run carries its decoded range in the physical XML text when applicable.
    pub start_byte: SafeInteger,
    pub end_byte: SafeInteger,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct CalsColumn {
    pub source: SafeInteger,
    pub colname: String,
    pub colwidth: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct CalsSection {
    pub name: &'static str,
    pub rows: Vec<CalsRow>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct CalsRow {
    pub number: SafeInteger,
    pub attributes: Attrs,
    pub entries: Vec<CalsEntry>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalsEntry {
    pub source: SafeInteger,
    pub tagged_node: SafeInteger,
    pub content: Vec<SafeInteger>,
    pub attributes: Attrs,
    #[serde(skip)]
    columns: (u64, u64),
    #[serde(skip)]
    rowspan: u64,
}
fn put(attrs: &mut Attrs, k: &str, v: &str, b: &mut Budget) -> Result<()> {
    b.charge(80 + k.len() + v.len())?;
    attrs.insert(k.into(), v.into());
    Ok(())
}
fn css(attrs: &Attrs, b: &mut Budget) -> Result<Attrs> {
    let mut out = Attrs::new();
    for (k, v) in attrs {
        b.charge(1 + k.len())?;
        if k.starts_with("css:") || k.starts_with("xml:") {
            put(&mut out, k, v, b)?;
        }
    }
    Ok(out)
}

struct View<'a> {
    tagged: &'a TaggedDocument,
    sorted: &'a ResolvedSource,
    nodes: &'a [HubPropertyNode],
    children: Vec<Vec<usize>>,
    rules: &'a catalog::RuleIndex,
    catalog: &'a [HubRule],
    source: &'a Source<'a>,
    empty: Attrs,
    legacy: bool,
}
impl View<'_> {
    fn props(&self, i: usize) -> &Attrs {
        &self.nodes[i].properties.attributes
    }
    fn region_style(&self, role: &str, b: &mut Budget) -> Result<&Attrs> {
        if !self.legacy {
            for &i in self.rules.matches(role, b)? {
                if self.catalog[i].layout_type == "table" {
                    return Ok(&self.catalog[i].properties.attributes);
                }
            }
        }
        Ok(&self.empty)
    }
    fn generated(&self, i: usize, name: &str) -> bool {
        self.tagged.nodes[i]
            .name
            .as_ref()
            .is_some_and(|q| q.namespace.as_deref() == Some(IDML) && q.local == name)
    }
    fn role(&self, s: Option<&str>, b: &mut Budget) -> Result<String> {
        let s = s.unwrap_or("");
        b.charge(64 + s.len().saturating_mul(12))?;
        Ok(crate::names::style_name(s).0)
    }
}

pub(super) fn project(
    sorted: &ResolvedSource,
    tagged: &TaggedDocument,
    nodes: &[HubPropertyNode],
    catalog: &mut [HubRule],
    ctx: &Context,
    b: &mut Budget,
) -> Result<Vec<CalsTable>> {
    let mut output = vec![];
    let rules = catalog::RuleIndex::new(catalog, b)?;
    if !sorted.tables.is_empty() {
        b.charge(tagged.nodes.len().saturating_mul(40) + catalog.len().saturating_mul(96))?;
        let mut view = View {
            legacy: ctx.legacy,
            source: &ctx.source,
            sorted,
            tagged,
            nodes,
            children: vec![vec![]; tagged.nodes.len()],
            rules: &rules,
            catalog,
            empty: Attrs::new(),
        };
        for (i, n) in tagged.nodes.iter().enumerate() {
            if let Some(p) = n.parent {
                view.children[p.get() as usize].push(i);
            }
        }
        let mut table_at = BTreeMap::new();
        let mut cell_at = BTreeMap::new();
        for (i, n) in tagged.nodes.iter().enumerate() {
            if !view.generated(i, "genTable") {
                continue;
            }
            let Some(src) = n.source_node else {
                continue;
            };
            let Ok(index) = sorted
                .tables
                .binary_search_by_key(&src, |t| t.primary.source)
            else {
                continue;
            };
            let table = build(&view, &sorted.tables[index], i, b)?;
            b.charge(80)?;
            table_at.insert(i, output.len());
            for s in &table.sections {
                for r in &s.rows {
                    for entry in &r.entries {
                        b.charge(64)?;
                        cell_at.insert(entry.tagged_node.get() as usize, output.len());
                    }
                }
            }
            output.push(table);
        }
        // X059 counts nested descendant CALS rows for its rowspan-to-bottom test,
        // but counts only sibling rows before the current row.
        b.charge(output.len().saturating_mul(8))?;
        let mut totals: Vec<usize> = output
            .iter()
            .map(|t| t.sections.iter().map(|s| s.rows.len()).sum())
            .collect();
        for idx in (0..output.len()).rev() {
            let i = output[idx].tagged_node.get() as usize;
            let mut p = tagged.nodes[i].parent;
            while let Some(n) = p {
                b.charge(1)?;
                let n = n.get() as usize;
                if let Some(&owner) = cell_at.get(&n) {
                    totals[owner] += totals[idx];
                    break;
                }
                if table_at.contains_key(&n) {
                    break;
                }
                p = tagged.nodes[n].parent;
            }
            borders::apply(&view, &mut output[idx], totals[idx], b)?;
            if !ctx.legacy {
                let table = &mut output[idx];
                rules.qualify_role(table.attributes.get_mut("role").unwrap(), "table", b)?;
                for entry in table
                    .sections
                    .iter_mut()
                    .flat_map(|s| &mut s.rows)
                    .flat_map(|r| &mut r.entries)
                {
                    rules.qualify_role(entry.attributes.get_mut("role").unwrap(), "cell", b)?;
                }
            }
        }
    }
    if !ctx.legacy {
        rules.qualify_rules(catalog, b)?;
    }
    borders::catalog(catalog, ctx.legacy, b)?;
    Ok(output)
}

fn build(v: &View, model: &TableModel, i: usize, b: &mut Budget) -> Result<CalsTable> {
    b.charge(512)?;
    let role = v.role(model.style.as_deref(), b)?;
    let rule = v.region_style(&role, b)?;
    let mut attrs = css(v.props(i), b)?;
    put(&mut attrs, "role", &role, b)?;
    if let Some(s) = &v.tagged.nodes[i].source_path {
        put(&mut attrs, "srcpath", s, b)?;
    }
    let mut table = CalsTable {
        source: model.primary.source,
        tagged_node: safe(i),
        attributes: attrs,
        cols: model.column_count,
        columns: vec![],
        sections: vec![],
        has_alternative: false,
        alternative_files: vec![],
        alternative_spans: vec![],
        suppressed_spans: vec![],
    };
    let mut widths = vec![];
    for (idx, c) in model.columns.iter().enumerate() {
        let raw = c.width.as_deref().unwrap_or("");
        b.charge(160 + raw.len())?;
        table.columns.push(CalsColumn {
            source: c.source,
            colname: format!("c{}", idx + 1),
            colwidth: values::length(raw, false)?,
        });
        if c.width.is_some() {
            widths.push(values::number(raw)?);
        }
    }
    let head = model.header_rows.map(|n| n.get());
    let body = model.body_rows.map(|n| n.get());
    let footer = model.footer_rows.is_some_and(|n| n.get() > 0);
    for (section, enabled, style_key) in [
        (
            "thead",
            head.is_some_and(|h| h > 0),
            "idml2xml:HeaderRegionCellStyle",
        ),
        ("tbody", true, "idml2xml:BodyRegionCellStyle"),
        ("tfoot", footer, "idml2xml:FooterRegionCellStyle"),
    ] {
        if !enabled {
            continue;
        }
        b.charge(128)?;
        let mut rows = vec![];
        let mut positions = BTreeMap::new();
        for &child in &v.children[i] {
            b.charge(8)?;
            let n = &v.tagged.nodes[child];
            if n.attributes
                .get("{http://ns.adobe.com/AdobeInDesign/4.0/}table")
                .map(String::as_str)
                != Some("cell")
            {
                continue;
            }
            let Some(mut src) = n.source_node else {
                continue;
            };
            if n.origin == TagOrigin::Embedded
                && let Some(parent) = n
                    .placement
                    .and_then(|p| v.sorted.ordered_nodes[p.get() as usize].parent)
            {
                src = v.sorted.ordered_nodes[parent.get() as usize].node;
            }
            let Ok(c) = model.cells.binary_search_by_key(&src, |c| c.source) else {
                continue;
            };
            let cell = &model.cells[c];
            let Some(row) = cell.row else {
                continue;
            };
            let y = row.get();
            let selected = match section {
                "thead" => head.is_some_and(|h| y < h),
                "tbody" => head
                    .zip(body)
                    .is_some_and(|(h, count)| y >= h && y < h + count),
                _ => head.zip(body).is_some_and(|(h, count)| y >= h + count),
            };
            if !selected {
                continue;
            }
            // group-by uses the lexical aid:rowname and first occurrence order.
            let key = &n.attributes["{http://ns.adobe.com/AdobeInDesign/4.0/}rowname"];
            b.charge(key.len())?;
            let pos = if let Some(&pos) = positions.get(key) {
                pos
            } else {
                b.charge(192)?;
                let pos = rows.len();
                positions.insert(key, pos);
                rows.push(CalsRow {
                    number: row,
                    attributes: borders::fill(rule, pos + 1, b)?,
                    entries: vec![],
                });
                pos
            };
            let explicit = n
                .attributes
                .get("{http://ns.adobe.com/AdobeInDesign/5.0/}cellstyle")
                .map(String::as_str)
                .unwrap_or("");
            let inherited = rule
                .get(style_key)
                .filter(|v| !v.is_empty() && v.as_str() != "n");
            let role = if explicit == "None" {
                inherited.map(|v| v.as_str()).unwrap_or(explicit)
            } else {
                explicit
            };
            let role = v.role(Some(role), b)?;
            rows[pos]
                .entries
                .push(entry(v, cell, child, &widths, &role, b)?);
        }
        table.sections.push(CalsSection {
            name: section,
            rows,
        });
    }
    epub::apply(v, i, &mut table, b)?;
    Ok(table)
}

fn entry(
    v: &View,
    cell: &TableCell,
    i: usize,
    widths: &[f64],
    role: &str,
    b: &mut Budget,
) -> Result<CalsEntry> {
    b.charge(224 + v.children[i].len().saturating_mul(8))?;
    let mut attrs = css(v.props(i), b)?;
    let col = cell
        .column
        .ok_or_else(|| invalid("Missing CALS entry column"))?
        .get()
        + 1;
    if v.tagged.nodes[i]
        .attributes
        .get("{http://ns.adobe.com/AdobeInDesign/4.0/}ccols")
        .is_none_or(String::is_empty)
    {
        return Err(EngineError::new(
            "invalid_table",
            "hub",
            "Missing CALS column span",
        ));
    }
    let width = cell.span.1.get();
    if width > 1 {
        put(&mut attrs, "namest", &format!("c{col}"), b)?;
        put(&mut attrs, "nameend", &format!("c{}", col + width - 1), b)?;
        let lo = (col - 1).min(widths.len() as u64) as usize;
        let hi = (col - 1 + width).min(widths.len() as u64) as usize;
        b.charge(hi - lo)?;
        let sum = widths[lo..hi].iter().sum::<f64>();
        put(
            &mut attrs,
            "css:width",
            &values::length(&sum.to_string(), false)?,
            b,
        )?;
    } else {
        put(&mut attrs, "colname", &format!("c{col}"), b)?;
    }
    if cell.span.0.get() > 1 {
        put(
            &mut attrs,
            "morerows",
            &(cell.span.0.get() - 1).to_string(),
            b,
        )?;
    }
    put(&mut attrs, "role", role, b)?;
    let content = v.children[i]
        .iter()
        .filter(|&&c| !native_properties(&v.tagged.nodes[c]))
        .map(|&c| safe(c))
        .collect();
    Ok(CalsEntry {
        source: cell.source,
        tagged_node: safe(i),
        attributes: attrs,
        content,
        columns: (col, col + width - 1),
        rowspan: cell.span.0.get(),
    })
}
