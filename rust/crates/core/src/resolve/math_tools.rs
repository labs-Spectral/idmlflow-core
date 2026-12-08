//! Source occurrences in Document.xsl order. Positions index the placed tree, so
//! two placements of the same physical source retain independent insertion points.
use super::*;

pub(super) fn resolve(
    t: &Tree,
    placements: &[ResolvedNode],
    b: &mut Budget,
) -> Result<Vec<ResolvedMathToolsField>> {
    let mut fields = Vec::new();
    let mut wrapper = None;
    b.work(placements.len())?;
    for (at, placement) in placements.iter().enumerate() {
        let i = placement.node.get() as usize;
        let parent = placement.parent.map(|p| p.get() as usize);
        // Nested content belongs to the outer field, including pre-existing MathML.
        if wrapper.is_some_and(|p| parent.is_some_and(|v| v >= p)) {
            continue;
        }
        wrapper = None;
        b.work(t.nodes[i].xml.attributes().len())?;
        let field = |kind, owner, boundary| ResolvedMathToolsField {
            kind,
            owner_placement: safe(owner),
            field_placement: safe(at),
            insertion_boundary: safe(boundary),
        };
        if t.attr(i, "MathToolsML").is_some() {
            // Properties precede the attribute field. All remaining content follows it.
            b.records(1)?;
            fields.push(field(MathSourceKind::MathToolsAttribute, at, at));
        }
        if t.name(i) == "MathToolsML"
            && let Some(p) = parent
        {
            if t.name(placements[p].node.get() as usize) == "Properties" {
                if let Some(owner) = placements[p].parent {
                    let owner = owner.get() as usize;
                    b.records(1)?;
                    fields.push(field(MathSourceKind::MathToolsProperty, owner, owner));
                }
            } else {
                b.records(1)?;
                fields.push(field(MathSourceKind::MathToolsElement, p, at));
            }
            wrapper = Some(at);
        }
    }
    // Relocated properties are the only fields that need the end of an owner subtree.
    if fields.iter().any(ResolvedMathToolsField::at_owner_exit) {
        b.indexes(placements.len())?;
        b.work(placements.len() + fields.len())?;
        let mut ends: Vec<_> = (1..=placements.len()).collect();
        for (i, node) in placements.iter().enumerate().rev() {
            if let Some(p) = node.parent {
                let p = p.get() as usize;
                ends[p] = ends[p].max(ends[i]);
            }
        }
        for f in fields.iter_mut().filter(|f| f.at_owner_exit()) {
            f.insertion_boundary = safe(ends[f.owner_placement.get() as usize]);
        }
    }
    b.work(
        fields
            .len()
            .saturating_mul(fields.len().max(1).ilog2() as usize + 1),
    )?;
    fields.sort_unstable_by_key(|f| {
        (
            f.insertion_boundary,
            !f.at_owner_exit(),
            std::cmp::Reverse(f.owner_placement),
            f.field_placement,
        )
    });
    Ok(fields)
}

impl ResolvedMathToolsField {
    pub(super) fn at_owner_exit(&self) -> bool {
        self.kind == MathSourceKind::MathToolsProperty
    }
}
