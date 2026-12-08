//! Anchor extracted frames at their original occurrence, preserving text order across frames.
use super::*;
#[derive(Default)]
pub(super) struct Frames {
    pub(super) before: BTreeMap<usize, Vec<usize>>,
    pub(super) after: BTreeMap<usize, Vec<usize>>,
    pub(super) extracted: BTreeSet<usize>,
}
impl Frames {
    pub(super) fn new(
        t: &TaggedDocument,
        s: &ResolvedSource,
        children: &[Vec<usize>],
        b: &mut Budget,
    ) -> Result<Self> {
        b.charge(t.nodes.len().saturating_mul(80))?;
        let mut scope = vec![None; t.nodes.len()];
        let mut last = BTreeMap::new();
        let mut frames = vec![];
        for (i, n) in t.nodes.iter().enumerate() {
            let mut owner = n.parent.and_then(|p| scope[p.get() as usize]);
            let name = n.name.as_ref().map(|q| q.local.as_str());
            match name {
                Some("genPara") if generated(n, "genPara") => owner = Some(i),
                Some("genFrame") if generated(n, "genFrame") => {
                    if let Some(para) = owner
                        && !children[i].is_empty()
                    {
                        frames.push((para, i));
                    }
                    owner = None;
                }
                Some("genTable") if generated(n, "genTable") => owner = None,
                Some("Note" | "Footnote") if n.origin == TagOrigin::Native => owner = None,
                _ => (),
            }
            if n.attributes
                .get("condition")
                .is_some_and(|v| v.contains("PageStart") || v.contains("PageEnd"))
            {
                owner = None;
            }
            if let (Some(para), Some(r)) = (owner, n.run) {
                let text =
                    &s.paragraphs[r.paragraph.get() as usize].runs[r.run.get() as usize].text;
                b.charge(text.len())?;
                if !text.trim_matches([' ', '\t', '\n', '\r']).is_empty() {
                    last.insert(para, i);
                }
            }
            scope[i] = owner;
        }
        let mut out = Self::default();
        for (para, frame) in frames {
            let map = if last.get(&para).is_some_and(|&t| t > frame) {
                &mut out.before
            } else {
                &mut out.after
            };
            map.entry(para).or_default().push(frame);
            out.extracted.insert(frame);
        }
        Ok(out)
    }
}
