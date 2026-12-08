//! Serialize immutable source/placement arenas, and derive auxiliary modes from the finalized Hub.
use super::{serialize::*, *};
mod compound;
mod fields;
mod header;
mod modes;
mod sorted;
mod tagged;
pub(crate) use compound::compound;
use compound::{bindings, source_range};
pub(crate) use modes::hub_out;
pub(crate) use sorted::sorted;
pub(crate) use tagged::tagged;

// X002's strip/preserve-space applies to direct children; xml:space is inherited.
#[derive(Clone, Copy, Default)]
struct Space {
    source: Option<usize>,
    inherited: bool,
    keep: bool,
    content: bool,
}
impl Space {
    fn element(
        c: &CompoundDocument,
        p: &Package,
        index: usize,
        q: &ExpandedName,
        parent: Space,
        budget: &mut Budget,
    ) -> Result<Self> {
        let (_, node) = c.source(p, index);
        let mut ancestor = c.nodes[index].parent.map(|n| n.get() as usize);
        let inherited = if let Some(space) = node.attribute(Some(XML), "space") {
            space == "preserve"
        } else if ancestor == parent.source {
            parent.inherited
        } else {
            // Sorting can place a story under a different frame or omit its packaging root.
            // Strip-space is evaluated against the source tree before that relocation.
            let mut preserve = false;
            while let Some(i) = ancestor {
                budget.charge(1)?;
                if let Some(space) = c.source(p, i).1.attribute(Some(XML), "space") {
                    preserve = space == "preserve";
                    break;
                }
                ancestor = c.nodes[i].parent.map(|n| n.get() as usize);
            }
            preserve
        };
        let content = q.namespace.is_none() && q.local == "Content";
        Ok(Self {
            source: Some(index),
            inherited,
            keep: inherited
                || content
                || q.namespace.is_none() && q.local == "Delimiter"
                || matches!(q.namespace.as_deref(), Some(DB | IDML)),
            content,
        })
    }
    fn retain(self, value: &str) -> bool {
        self.keep
            || value
                .bytes()
                .any(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    }
}
