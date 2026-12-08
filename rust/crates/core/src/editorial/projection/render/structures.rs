use super::*;
impl Renderer<'_> {
    pub(super) fn image_content(&mut self, k: usize, id: Option<&str>) -> Result<Vec<Value>> {
        let r = &self.prep.public.resources[k];
        spend(&mut self.left, id.map_or(0, str::len))?;
        let alt = r.alternative.as_deref().unwrap_or("");
        Ok(if let Some(reason) = r.placeholder {
            let reason = match reason {
                MediaPlaceholder::Missing => "missing",
                MediaPlaceholder::Ambiguous => "ambiguous",
                MediaPlaceholder::NonEmbeddable => "unsupported format",
                MediaPlaceholder::InvalidData => "invalid image data",
                MediaPlaceholder::Budget => "media budget",
                MediaPlaceholder::ExtractionDisabled => "extraction disabled",
            };
            let label = r.original_reference.as_deref().unwrap_or("");
            spend(&mut self.left, label.len() + alt.len() + 80)?;
            let mut visible = format!("[Image unavailable ({reason})");
            for text in [label, alt] {
                if !text.is_empty() {
                    visible.push_str(" — ");
                    visible.push_str(text);
                }
            }
            visible.push(']');
            self.prose(&visible, true)?
        } else {
            let path = r
                .path
                .as_deref()
                .ok_or_else(|| at("missing_media", "Missing qualified image path", &r.source))?;
            spend(&mut self.left, path.len() + 192)?;
            let v = self.prose(alt, false)?;
            vec![tag(
                "Image",
                tuple!(self.attrs(&[], id), arr(v), tuple!(path, "")),
            )]
        })
    }
    pub(super) fn figure(&mut self, pos: SafeInteger, rules: &[SafeInteger]) -> Result<Value> {
        let mut body = vec![];
        let mut captions = BTreeSet::new();
        for j in 0..self.figures[&pos].len() {
            let k = self.figures[&pos][j];
            let r = &self.prep.public.resources[k];
            if let Some(c) = r.caption_node {
                captions.insert(c);
            }
            let mut inline = self.image_content(k, None)?;
            for &ri in rules {
                inline = self.character(
                    &self.m.profile.rules[idx(ri)],
                    r.placement,
                    inline::CharacterSource::Graphic,
                    inline,
                    &r.source,
                )?;
            }
            let linked = self.link(r.placement, inline)?;
            body.push(tag("Plain", arr(linked)));
        }
        let mut caption = vec![];
        for c in captions {
            caption.extend(self.blocks(Scope::Caption(pos, c))?);
        }
        let id = self.s.native.attr(self.s.node(pos), "Self");
        spend(&mut self.left, id.map_or(0, str::len) + 160)?;
        Ok(tag(
            "Figure",
            tuple!(
                self.attrs(&[], id),
                tuple!(Value::Null, arr(caption)),
                arr(body)
            ),
        ))
    }
    pub(super) fn table(&mut self, i: usize, pos: SafeInteger) -> Result<Value> {
        let t = &self.e.resolved.tables[i];
        let source = self.s.native.source(t.primary.source, &mut self.left)?;
        let bad = || {
            at(
                "invalid_pandoc_table",
                "Incomplete or inconsistent native table grid",
                &source,
            )
        };
        let coordinate = |n: SafeInteger| {
            usize::try_from(n.get())
                .map_err(|_| EngineError::limit("Table coordinate exceeds addressable range"))
        };
        let cols = t
            .column_count
            .map(coordinate)
            .transpose()?
            .or_else(|| (!t.columns.is_empty()).then_some(t.columns.len()))
            .ok_or_else(bad)?;
        let head = t.header_rows.map(coordinate).transpose()?.unwrap_or(0);
        let foot = t.footer_rows.map(coordinate).transpose()?.unwrap_or(0);
        let rows = if let Some(n) = t.body_rows {
            head.checked_add(coordinate(n)?)
                .and_then(|n| n.checked_add(foot))
                .ok_or_else(bad)?
        } else {
            let mut rows = 0;
            for cell in &t.cells {
                rows = rows.max(
                    coordinate(cell.row.ok_or_else(bad)?)?
                        .checked_add(coordinate(cell.span.0)?)
                        .ok_or_else(bad)?,
                );
            }
            rows
        };
        if cols == 0 || rows == 0 || head.saturating_add(foot) > rows {
            return Err(bad());
        }
        let area = rows.checked_mul(cols).ok_or_else(bad)?;
        spend(
            &mut self.left,
            area.saturating_mul(32)
                .saturating_add(cols.saturating_add(rows).saturating_mul(250)),
        )?;
        let mut grid = vec![false; area];
        let mut cells = vec![Vec::new(); rows];
        for cell in &t.cells {
            let row = coordinate(cell.row.ok_or_else(bad)?)?;
            let col = coordinate(cell.column.ok_or_else(bad)?)?;
            let (h, w) = (coordinate(cell.span.0)?, coordinate(cell.span.1)?);
            if h == 0 || w == 0 || row.saturating_add(h) > rows || col.saturating_add(w) > cols {
                return Err(bad());
            }
            for y in row..row + h {
                for x in col..col + w {
                    if std::mem::replace(&mut grid[y * cols + x], true) {
                        return Err(bad());
                    }
                }
            }
            let mut places = self
                .s
                .occurrences
                .get(&cell.source)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&p| self.s.anchor(p, t.primary.source) == Some(pos));
            let cp = places.next().ok_or_else(bad)?;
            if places.next().is_some() {
                return Err(bad());
            }
            drop(places);
            let blocks = self.blocks(Scope::Body(cp))?;
            cells[row].push((col, tuple!(attr(), leaf("AlignDefault"), h, w, arr(blocks))));
        }
        if grid.contains(&false) {
            return Err(bad());
        }
        let mut groups: [Vec<Value>; 3] = Default::default();
        for (row, mut data) in cells.into_iter().enumerate() {
            data.sort_by_key(|c| c.0);
            let cells = data.into_iter().map(|(_, v)| v).collect();
            let group = if row < head {
                0
            } else if row >= rows - foot {
                2
            } else {
                1
            };
            groups[group].push(tuple!(attr(), arr(cells)));
        }
        let [h, b, f] = groups;
        let caption = if let Some(c) = t.caption {
            self.blocks(Scope::Caption(pos, c))?
        } else {
            vec![]
        };
        let widths = (0..cols)
            .map(|_| tuple!(leaf("AlignDefault"), leaf("ColWidthDefault")))
            .collect();
        spend(
            &mut self.left,
            self.s
                .native
                .attr(t.primary.source, "Self")
                .map_or(0, str::len)
                + 160,
        )?;
        Ok(tag(
            "Table",
            tuple!(
                self.attrs(&[], self.s.native.attr(t.primary.source, "Self")),
                tuple!(Value::Null, arr(caption)),
                arr(widths),
                tuple!(attr(), arr(h)),
                tuple!(tuple!(attr(), 0, tuple!(), arr(b))),
                tuple!(attr(), arr(f))
            ),
        ))
    }
}
