use super::*;
impl Projection<'_> {
    pub(super) fn pile(&mut self, n: &Node) -> R<Node> {
        let align = n.field("halign");
        let group = align == "al"
            && n.children("slot").any(|s| {
                s.children("char")
                    .any(|c| c.field("mt_code_value") == "0x003D")
            });
        let mut rows = vec![];
        for s in n.children("slot") {
            let cell = if group {
                el("mtd", self.sequence(&s.kids)?).attr("columnalign", "left")
            } else {
                el("mtd", self.node(s)?)
            };
            rows.push(el("mtr", vec![cell]));
        }
        let t = el("mtable", rows);
        Ok(match align {
            "left" | "right" => t.attr("columnalign", align),
            "dec" => t.attr("groupalign", "decimalpoint"),
            _ => t,
        })
    }
    pub(super) fn matrix(&mut self, n: &Node) -> R<Node> {
        let cols = n.field("cols").parse::<usize>().unwrap_or(0);
        let declared_rows = n.field("rows").parse::<usize>().unwrap_or(0);
        let cells = n
            .kids
            .iter()
            .filter(|c| matches!(c.name.as_str(), "slot" | "pile"))
            .count();
        // The stylesheet tests the effective boolean value of the nonempty debug string.
        if declared_rows.checked_mul(cols) != Some(cells) {
            self.charge(256)?;
            self.messages.push(("matrix_dimension_mismatch",format!(
                "Number of slots/piles doesnt match table definition! {cells} slot|pile. {declared_rows} rows. {cols} cols."
            )));
        }
        let mut rows = vec![];
        let mut row = vec![];
        for c in n
            .kids
            .iter()
            .filter(|c| matches!(c.name.as_str(), "slot" | "pile"))
        {
            if cols != 0 && row.len() == cols {
                rows.push(el("mtr", std::mem::take(&mut row)))
            }
            row.push(el("mtd", self.node(c)?));
        }
        if !row.is_empty() {
            rows.push(el("mtr", row))
        }
        let mut t = el("mtable", rows);
        t = match n.field("h_just") {
            "" => t.attr("columnalign", "left"),
            "center" => t.attr("columnalign", "right"),
            _ => t,
        };
        let mut frame = vec![];
        for (field, attribute) in [("row_parts", "rowlines"), ("col_parts", "columnlines")] {
            let lines = n
                .children(field)
                .map(|n| match n.scalar() {
                    "0" => "none",
                    "1" => "solid",
                    _ => "dashed",
                })
                .collect::<Vec<_>>();
            if let (Some(first), Some(last)) = (lines.first(), lines.last()) {
                frame.extend([*first, *last])
            }
            if lines.len() > 2 && lines[1..lines.len() - 1].iter().any(|x| *x != "none") {
                t = t.attr(attribute, &lines[1..lines.len() - 1].join(" "))
            }
        }
        if let Some(&line) = frame.first()
            && line != "none"
            && frame.iter().all(|l| *l == line)
        {
            t = t.attr("frame", line)
        }
        for h in n.children("h_just") {
            self.node(h)?;
        }
        Ok(t)
    }
}
