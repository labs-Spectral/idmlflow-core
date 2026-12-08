//! Compatibility selection of native attributes and Properties at their projected parents.
use super::elements::{qname, set, spelling};
use super::*;
impl Output<'_> {
    pub(super) fn range_ancestor(
        &self,
        mut at: usize,
        name: &str,
        b: &mut Budget,
    ) -> Result<Option<usize>> {
        while let Some(p) = self.v.source.ordered_nodes[at].parent {
            b.work(1)?;
            at = p.get() as usize;
            if self.v.name(at) == name {
                return Ok(Some(at));
            }
            // The pstyle XPath can select an intervening XML ancestor. The cstyle
            // XPath selects the nearest native CSR regardless of intervening markup.
            if name == "ParagraphStyleRange" && matches!(self.v.name(at), "Story" | "XMLElement") {
                break;
            }
        }
        Ok(None)
    }
    pub(super) fn style_metadata(
        &self,
        n: &mut TaggedNode,
        id: &str,
        b: &mut Budget,
    ) -> Result<()> {
        b.work(id.len())?;
        b.bytes(id.len().saturating_mul(10))?;
        let escaped = crate::names::unescape_style(id).0;
        let clean = crate::names::remove_style_type(&escaped);
        set(n, Some(NS), "sne", &escaped, b)?;
        set(n, Some(NS), "rst", &clean, b)
    }
    pub(super) fn native_attributes(
        &self,
        n: &mut TaggedNode,
        src: usize,
        except: &[&str],
        b: &mut Budget,
    ) -> Result<()> {
        for a in self.v.xml(src).attributes() {
            b.work(1)?;
            if a.name.namespace.is_none() && except.contains(&a.name.local.as_str()) {
                continue;
            }
            set(n, a.name.namespace.as_deref(), &a.name.local, &a.value, b)?;
        }
        Ok(())
    }
    pub(super) fn range_attributes(
        &self,
        n: &mut TaggedNode,
        at: usize,
        style: &str,
        b: &mut Budget,
    ) -> Result<()> {
        self.native_attributes(n, self.v.src(at), &[style, "srcpath"], b)?;
        if let Some(id) = self.v.xml(self.v.src(at)).attribute(None, style)
            && !(style == "AppliedCharacterStyle"
                && id == "CharacterStyle/$ID/[No character style]")
        {
            let value = spelling(id, b)?;
            let key = if style == "AppliedCharacterStyle" {
                "cstyle"
            } else {
                "pstyle"
            };
            if n.attributes.get(&format!("{{{AID}}}{key}")) != Some(&value) {
                set(n, Some(NS), style, &value, b)?;
            }
        }
        Ok(())
    }
    pub(super) fn copy_property_tree(
        &mut self,
        root: usize,
        parent: usize,
        b: &mut Budget,
    ) -> Result<()> {
        const XML: &str = "http://www.w3.org/XML/1998/namespace";
        let mut ancestor = Some(self.v.src(root));
        let mut initial = false;
        while let Some(src) = ancestor {
            b.work(1)?;
            if let Some(value) = self.v.xml(src).attribute(Some(XML), "space") {
                initial = value == "preserve";
                break;
            }
            ancestor = self.v.compound.nodes[src].parent.map(|p| p.get() as usize);
        }
        let mut stack = vec![(root, parent, initial, false)];
        while let Some((at, parent, inherited, keep_ws)) = stack.pop() {
            b.records(1)?;
            let src = self.v.src(at);
            let xml = self.v.xml(src);
            if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = &xml.kind {
                b.work(value.len())?;
                if !keep_ws
                    && value
                        .bytes()
                        .all(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r'))
                {
                    continue;
                }
            }
            let preserve = xml
                .attribute(Some(XML), "space")
                .map_or(inherited, |s| s == "preserve");
            let keep_ws = preserve
                || xml.element_name().is_some_and(|q| {
                    matches!(
                        q.namespace.as_deref(),
                        Some(NS | "http://docbook.org/ns/docbook")
                    ) || (q.namespace.is_none()
                        && matches!(q.local.as_str(), "Content" | "Delimiter"))
                });
            let name = xml
                .element_name()
                .map(|q| qname(q.prefix.as_deref(), q.namespace.as_deref(), &q.local, b))
                .transpose()?;
            let mut n = TaggedNode {
                endnote_owner: None,
                note_text_range: None,
                math_tools_field: None,
                parent: Some(safe(parent)),
                placement: Some(safe(at)),
                source_node: Some(safe(src)),
                origin: TagOrigin::Native,
                name,
                attributes: Default::default(),
                namespaces: Default::default(),
                source_path: None,
                run: None,
            };
            self.native_attributes(&mut n, src, &[], b)?;
            for ns in &xml.namespace_declarations {
                b.indexes(1)?;
                n.namespaces
                    .insert(b.string(&ns.prefix)?, b.string(&ns.uri)?);
            }
            let index = self.nodes.len();
            self.nodes.push(n);
            b.indexes(self.v.children[at].len())?;
            stack.extend(
                self.v.children[at]
                    .iter()
                    .rev()
                    .map(|&c| (c, index, preserve, keep_ws)),
            );
        }
        Ok(())
    }
    pub(super) fn table_attributes(
        &self,
        n: &mut TaggedNode,
        at: usize,
        b: &mut Budget,
    ) -> Result<()> {
        let xml = self.v.xml(self.v.src(at));
        let attr = |k| xml.attribute(None, k).unwrap_or("");
        if local(xml) == "Table" {
            set(n, Some(AID), "table", "table", b)?;
            set(n, Some(AID), "tcols", attr("ColumnCount"), b)?;
            for (k, source) in [
                ("header-row-count", "HeaderRowCount"),
                ("body-row-count", "BodyRowCount"),
                ("footer-row-count", "FooterRowCount"),
            ] {
                set(n, Some(AID), k, attr(source), b)?;
            }
            let mut rows = 0;
            let mut width = 0.;
            for &child in &self.v.children[at] {
                b.work(1)?;
                match self.v.name(child) {
                    "Row" => rows += 1,
                    "Column" => {
                        if let Some(value) = self
                            .v
                            .xml(self.v.src(child))
                            .attribute(None, "SingleColumnWidth")
                        {
                            b.work(value.len())?;
                            width += value.parse::<f64>().unwrap_or(f64::NAN);
                        }
                    }
                    _ => (),
                }
            }
            set(n, Some(AID), "trows", &rows.to_string(), b)?;
            set(n, Some(NS), "width", &width.to_string(), b)?;
            set(
                n,
                Some(AID5),
                "tablestyle",
                &spelling(attr("AppliedTableStyle"), b)?,
                b,
            )?;
            for a in xml.attributes() {
                if a.name.namespace.is_none()
                    && (matches!(a.name.local.as_str(), "SpaceBefore" | "SpaceAfter")
                        || [
                            "BorderStrokeWeight",
                            "BorderStrokeType",
                            "BorderStrokeColor",
                        ]
                        .iter()
                        .any(|k| a.name.local.contains(k)))
                {
                    set(n, None, &a.name.local, &a.value, b)?;
                }
            }
        } else {
            let (col, row) = attr("Name").split_once(':').unwrap_or((attr("Name"), ""));
            let width = self.v.cell_widths.get(&at).copied().unwrap_or("");
            for (k, v) in [
                ("table", "cell"),
                ("ccols", attr("ColumnSpan")),
                ("crows", attr("RowSpan")),
                ("colname", col),
                ("rowname", row),
                ("ccolwidth", width),
            ] {
                set(n, Some(AID), k, v, b)?;
            }
            self.native_attributes(n, self.v.src(at), &["srcpath"], b)?;
            if let Some(id) = xml.attribute(None, "AppliedCellStyle") {
                self.style_metadata(n, id, b)?;
            }
            let style = spelling(attr("AppliedCellStyle"), b)?;
            set(n, Some(AID5), "cellstyle", &style, b)?;
        }
        Ok(())
    }
}
