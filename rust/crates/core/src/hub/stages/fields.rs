//! Replay the resolved physical field at the boundary retained by each stage.
use super::*;

pub(super) struct Fields<'a> {
    sorted: &'a ResolvedSource,
    source: &'a Source<'a>,
    compound: &'a CompoundDocument,
    package: &'a Package,
    prepared: bool,
}
impl<'a> Fields<'a> {
    pub(super) fn new(
        sorted: &'a ResolvedSource,
        source: &'a Source<'a>,
        compound: &'a CompoundDocument,
        package: &'a Package,
    ) -> Self {
        let opts = &sorted.effective_options;
        Self {
            sorted,
            source,
            compound,
            package,
            prepared: opts
                .values
                .get("build-MathML-from-MathTools")
                .and_then(|v| v.as_bool())
                .unwrap_or(opts.entrypoint == "P009"),
        }
    }
    pub(super) fn omissions(&self, b: &mut Budget) -> Result<Vec<bool>> {
        let n = self.sorted.ordered_nodes.len();
        if !self.prepared
            || self.sorted.math_tools_fields.is_empty()
                && !self
                    .source
                    .xml
                    .iter()
                    .any(|node| node.attribute(None, "MTMathZone").is_some())
        {
            return Ok(vec![]);
        }
        b.charge(n.saturating_mul(2))?;
        let mut math = vec![false; n];
        let mut empty = vec![false; n];
        for f in &self.sorted.math_tools_fields {
            let owner = f.owner_placement.get() as usize;
            let value = self.value(f, b)?;
            empty[owner] |= value.is_empty();
            if value.contains('<') {
                let (arena, _) = self.fragment(&value, b)?;
                math[owner] |= arena.nodes.iter().any(|n| {
                    n.element_name().is_some_and(|q| {
                        q.local == "math"
                            && q.namespace.as_deref() == Some("http://www.w3.org/1998/Math/MathML")
                    })
                });
            }
        }
        super::super::equations::prepared_omissions(self.source, self.sorted, math, &empty, b)
    }
    fn value(&self, f: &ResolvedMathToolsField, b: &mut Budget) -> Result<String> {
        let i = self.sorted.ordered_nodes[f.field_placement.get() as usize]
            .node
            .get() as usize;
        if f.kind == MathSourceKind::MathToolsAttribute {
            let v = self.source.attr(i, "MathToolsML").unwrap();
            b.charge(v.len())?;
            Ok(v.into())
        } else {
            self.source.text(i, b)
        }
    }
    fn fragment(&self, value: &str, b: &mut Budget) -> Result<(XmlArena, String)> {
        b.charge(value.len().saturating_mul(4) + 32)?;
        let value = crate::math::remove_mathtools_declaration(value);
        let envelope = format!("<wrapper>{value}</wrapper>");
        let limits = &self.package.metadata.limits;
        let mut budget = crate::xml::XmlBudget {
            nodes_left: limits.max_xml_nodes.get().min(b.0 / 32),
            text_left: limits.max_xml_text_bytes.get().min(b.0),
        };
        let arena = XmlArena::parse(envelope.as_bytes(), limits, &mut budget)?;
        b.charge(arena.nodes.len().saturating_mul(32))?;
        Ok((arena, value))
    }
    pub(super) fn write(
        &self,
        index: usize,
        preview: bool,
        w: &mut Writer,
        b: &mut Budget,
    ) -> Result<()> {
        let f = &self.sorted.math_tools_fields[index];
        let i = self.sorted.ordered_nodes[f.field_placement.get() as usize]
            .node
            .get() as usize;
        if !self.prepared && !preview && f.kind != MathSourceKind::MathToolsAttribute {
            return source_range(
                self.compound,
                self.package,
                self.source,
                i..self.source.end[i],
                w,
                b,
            );
        }
        let value = self.value(f, b)?;
        if !preview {
            w.raw("<MathToolsML>")?;
        }
        if self.prepared {
            let (arena, value) = self.fragment(&value, b)?;
            if preview {
                for n in &arena.nodes {
                    if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = &n.kind {
                        w.text(value)?;
                    }
                }
            } else {
                w.raw(&value)?;
            }
        } else {
            w.text(&value)?;
        }
        if !preview {
            w.close("MathToolsML")?;
        }
        Ok(())
    }
}
