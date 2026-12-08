//! Physical tables in compound preorder. All node coordinates here address the immutable
//! compound, including cells and conditional ranges omitted by compatibility projection.
use super::*;
use serde::Serialize;
use std::collections::BTreeSet;

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableModel {
    pub primary: TableVariant,
    pub epub_alternative: Option<TableVariant>,
    pub caption: Option<SafeInteger>,
    pub column_count: Option<SafeInteger>,
    pub header_rows: Option<SafeInteger>,
    pub body_rows: Option<SafeInteger>,
    pub footer_rows: Option<SafeInteger>,
    pub style: Option<String>,
    pub columns: Vec<TableColumn>,
    /// Physical Row nodes in source order. Cell coordinates use the source Name.
    pub rows: Vec<TableRow>,
    pub cells: Vec<TableCell>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct TableVariant {
    pub source: SafeInteger,
    /// Ordered contributing physical nodes, including malformed or suppressed alternatives.
    pub parts: Vec<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct TableRow {
    pub source: Option<SafeInteger>,
    pub number: Option<SafeInteger>,
    pub section: Option<TableSection>,
    /// Indices in TableModel::cells in document order.
    pub cells: Vec<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TableSection {
    Head,
    Body,
    Foot,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct TableColumn {
    pub source: SafeInteger,
    pub width: Option<String>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableCell {
    pub source: SafeInteger,
    pub row: Option<SafeInteger>,
    pub column: Option<SafeInteger>,
    /// RowSpan then ColumnSpan. Missing attributes stay observable on the immutable source.
    pub span: (SafeInteger, SafeInteger),
    pub style: Option<String>,
    /// Ordered roots of the original content subtrees, including nested tables.
    pub content: Vec<SafeInteger>,
    /// Physical reference nodes in this cell, addressable in the native reference graph.
    pub references: Vec<SafeInteger>,
}

fn invalid(message: &str) -> EngineError {
    EngineError::new("invalid_table", "resolve", message)
}

fn area(rows: u64, cols: u64) -> Result<usize> {
    rows.checked_mul(cols)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| {
            EngineError::new(
                "limit_exceeded",
                "resolve",
                "Table grid exceeds addressable range",
            )
        })
}
fn section(t: &TableModel, row: Option<SafeInteger>) -> Option<TableSection> {
    let n = row?.get();
    let h = t.header_rows?.get();
    if n < h {
        return Some(TableSection::Head);
    }
    if n < h + t.body_rows?.get() {
        return Some(TableSection::Body);
    }
    if t.footer_rows.is_some_and(|f| f.get() > 0) {
        return Some(TableSection::Foot);
    }
    None
}
fn number(text: &str, b: &mut Budget) -> Result<SafeInteger> {
    b.work(text.len())?;
    text.trim()
        .parse::<u64>()
        .ok()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| invalid("Expected a nonnegative safe table coordinate"))
}

pub(super) fn build(t: &Tree, graph: &ReferenceGraph, b: &mut Budget) -> Result<Vec<TableModel>> {
    let mut tables = vec![];
    b.work(t.nodes.len())?;
    for i in 0..t.nodes.len() {
        if t.name(i) != "Table" {
            continue;
        }
        b.records(1)?;
        let count = |key, b: &mut Budget| t.attr(i, key).map(|s| number(s, b)).transpose();
        let mut model = TableModel {
            primary: TableVariant {
                source: safe(i),
                parts: vec![],
            },
            epub_alternative: None,
            caption: None,
            column_count: count("ColumnCount", b)?,
            header_rows: count("HeaderRowCount", b)?,
            body_rows: count("BodyRowCount", b)?,
            footer_rows: count("FooterRowCount", b)?,
            style: t
                .attr(i, "AppliedTableStyle")
                .map(|s| b.string(s))
                .transpose()?,
            columns: vec![],
            rows: vec![],
            cells: vec![],
        };
        let dims = [model.header_rows, model.body_rows, model.footer_rows];
        let rows = dims.iter().flatten().map(|n| n.get()).sum::<u64>();
        let cols = model.column_count.map_or(0, |n| n.get());
        b.work(area(rows.max(1), cols.max(1))?)?;
        let mut row_index = BTreeMap::new();
        let mut occupied = BTreeSet::new();
        for &c in &t.nodes[i].children {
            b.work(1)?;
            match t.name(c) {
                "Column" => {
                    b.records(1)?;
                    model.columns.push(TableColumn {
                        source: safe(c),
                        width: t
                            .attr(c, "SingleColumnWidth")
                            .map(|s| b.string(s))
                            .transpose()?,
                    });
                }
                "Row" => {
                    b.records(1)?;
                    let number = t.attr(c, "Name").map(|s| number(s, b)).transpose()?;
                    let section = section(&model, number);
                    if let Some(key) = number {
                        row_index.entry(key).or_insert(model.rows.len());
                    }
                    model.rows.push(TableRow {
                        source: Some(safe(c)),
                        number,
                        section,
                        cells: vec![],
                    });
                }
                "Caption" => {
                    model.caption.get_or_insert(safe(c));
                }
                "XMLElement" if t.attr(c, "MarkupTag") == Some("XMLTag/caption") => {
                    model.caption.get_or_insert(safe(c));
                }
                "Cell" => {
                    let cell = cell(t, c, graph, &mut occupied, b)?;
                    model.cells.push(cell);
                }
                _ => {}
            }
        }
        for (index, cell) in model.cells.iter().enumerate() {
            if let Some(n) = cell.row {
                b.indexes(1)?;
                let slot = if let Some(&slot) = row_index.get(&n) {
                    slot
                } else {
                    b.records(1)?;
                    let slot = model.rows.len();
                    model.rows.push(TableRow {
                        source: None,
                        number: Some(n),
                        section: section(&model, Some(n)),
                        cells: vec![],
                    });
                    row_index.insert(n, slot);
                    slot
                };
                model.rows[slot].cells.push(safe(index));
            }
        }
        // Stop at nested tables: each alternative belongs to its nearest table.
        let mut j = i + 1;
        while j < t.nodes[i].end {
            b.work(1)?;
            if t.name(j) == "Table" {
                j = t.nodes[j].end;
                continue;
            }
            if t.name(j) == "CharacterStyleRange"
                && t.attr(j, "AppliedConditions") == Some("Condition/EpubAlternative")
            {
                b.indexes(1)?;
                model
                    .epub_alternative
                    .get_or_insert_with(|| TableVariant {
                        source: safe(j),
                        parts: vec![],
                    })
                    .parts
                    .push(safe(j));
            }
            j += 1;
        }
        tables.push(model);
    }
    Ok(tables)
}

fn cell(
    t: &Tree,
    i: usize,
    graph: &ReferenceGraph,
    occupied: &mut BTreeSet<(u64, u64)>,
    b: &mut Budget,
) -> Result<TableCell> {
    b.records(1)?;
    let (column, row) = match t.attr(i, "Name") {
        Some(name) => {
            b.work(name.len())?;
            let (c, r) = name
                .split_once(':')
                .ok_or_else(|| invalid("Expected col:row cell name"))?;
            (Some(number(c, b)?), Some(number(r, b)?))
        }
        None => (None, None),
    };
    let span = |key, b: &mut Budget| number(t.attr(i, key).unwrap_or("1"), b);
    let (height, width) = (span("RowSpan", b)?, span("ColumnSpan", b)?);
    if height.get() == 0 || width.get() == 0 {
        return Err(invalid("Cell spans must be positive"));
    }
    let area = area(height.get(), width.get())?;
    b.work(area)?;
    if let (Some(r), Some(c)) = (row, column) {
        if r.get() + height.get() > MAX_SAFE_INTEGER || c.get() + width.get() > MAX_SAFE_INTEGER {
            return Err(invalid("Table extent exceeds safe domain"));
        }
        b.bytes(area.checked_mul(32).ok_or_else(|| {
            EngineError::new(
                "limit_exceeded",
                "resolve",
                "Table occupancy exceeds addressable range",
            )
        })?)?;
        for y in r.get()..r.get() + height.get() {
            for x in c.get()..c.get() + width.get() {
                if !occupied.insert((y, x)) {
                    return Err(invalid("Overlapping table cells"));
                }
            }
        }
    }
    let mut content = vec![];
    for &child in &t.nodes[i].children {
        b.work(1)?;
        if t.name(child) != "Properties" {
            b.indexes(1)?;
            content.push(safe(child));
        }
    }
    let mut references = vec![];
    for (&source, _) in graph.nodes.range(safe(i + 1)..safe(t.nodes[i].end)) {
        b.indexes(1)?;
        references.push(source);
    }
    Ok(TableCell {
        source: safe(i),
        row,
        column,
        span: (height, width),
        style: t
            .attr(i, "AppliedCellStyle")
            .map(|s| b.string(s))
            .transpose()?,
        content,
        references,
    })
}
