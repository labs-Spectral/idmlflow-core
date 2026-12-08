use super::*;
use WorkspaceReason::*;
use geometry::{bounds, matrix, object, path};
struct DocumentGeometry {
    pages: BTreeMap<usize, Vec<usize>>,
    page_count: usize,
    single_paged: bool,
    width: Option<f64>,
    inside: Option<f64>,
    outside: Option<f64>,
}
impl DocumentGeometry {
    fn new(t: &Tree, b: &mut Budget) -> Result<Self> {
        let mut g = Self {
            pages: BTreeMap::new(),
            page_count: 0,
            single_paged: true,
            width: None,
            inside: None,
            outside: None,
        };
        for i in 0..t.nodes.len() {
            match t.name(i) {
                "Spread" => g.single_paged &= t.attr(i, "PageCount") == Some("1"),
                "Page" if t.nodes[i].parent.is_some_and(|p| t.name(p) == "Spread") => {
                    b.records(1)?;
                    g.pages
                        .entry(t.nodes[i].parent.unwrap())
                        .or_default()
                        .push(i);
                    g.page_count += 1;
                }
                "DocumentPreference" => {
                    let mut number = |key| -> Result<Option<f64>> {
                        let Some(s) = t.attr(i, key) else {
                            return Ok(None);
                        };
                        b.work(s.len())?;
                        Ok(s.parse::<f64>().ok().filter(|v| v.is_finite()))
                    };
                    g.width = g.width.or(number("PageWidth")?);
                    g.inside = g.inside.or(number("DocumentBleedInsideOrLeftOffset")?);
                    g.outside = g.outside.or(number("DocumentBleedOutsideOrRightOffset")?);
                }
                _ => (),
            }
        }
        Ok(g)
    }
    fn pages(&self, s: Option<usize>) -> &[usize] {
        s.and_then(|s| self.pages.get(&s))
            .map_or(&[], Vec::as_slice)
    }
    fn predicate(
        &self,
        t: &Tree,
        i: usize,
        p: geometry::Path,
        tolerance: f64,
        b: &mut Budget,
    ) -> Result<(bool, WorkspaceReason)> {
        let Some(spread) = t.nodes[i].spread else {
            return Ok((false, NoSpread));
        };
        if t.attr(spread, "ItemTransform")
            .is_some_and(|s| !s.starts_with("1 0 0 1 "))
        {
            return Ok((true, NonstandardSpread));
        }
        if !matches!(t.name(i), "TextFrame" | "Rectangle") {
            return Ok((true, UnsupportedShape));
        }
        if p.count < 4 {
            return Ok((false, IncompletePath));
        }
        let sx = matrix(t, spread, b)?[4];
        let mut center = sx + matrix(t, i, b)?[4];
        let mut parent = t.nodes[i].parent;
        while let Some(n) = parent {
            b.work(1)?;
            if t.name(n) == "Group" {
                center += matrix(t, n, b)?[4];
            }
            parent = t.nodes[n].parent;
        }
        let left = center + p.first[0];
        let right = center + p.third[0];
        let pages = self.pages(Some(spread));
        let width = match pages.first() {
            Some(&p) => bounds(t, p, b)?.map(|v| v[3]).or(self.width),
            None => self.width,
        };
        let binding = if let Some(s) = t.attr(spread, "BindingLocation") {
            b.work(s.len())?;
            s.parse::<f64>().ok()
        } else {
            None
        };
        let has_left = binding.is_some_and(|v| !pages.is_empty() && v > 0.);
        let has_right =
            binding.is_some_and(|v| !pages.is_empty() && ((pages.len() - 1) as f64) >= v);
        let outside_single = right < 0.0001
            && has_left
            && !has_right
            && self.page_count == 1
            && !width
                .zip(self.outside)
                .is_some_and(|(w, bleed)| left.abs() < sx + w.abs() + bleed + tolerance);
        let missing_side = !self.single_paged
            && ((right < 0.0001 && !has_left && has_right)
                || (left > -0.0001 && !has_right && has_left));
        let past_left = center < 0.0001
            && width
                .zip(self.inside)
                .is_some_and(|(w, bleed)| right.abs() > sx + w.abs() + bleed + tolerance);
        let past_right = center > -0.0001
            && width
                .zip(self.outside)
                .is_some_and(|(w, bleed)| left.abs() >= sx + w + bleed + tolerance);
        let inside = !(outside_single || missing_side || past_left || past_right);
        Ok((inside, if inside { Inside } else { Outside }))
    }
}

pub(super) fn boundary(
    t: &Tree,
    effects: &ResolutionEffects,
    o: &ResolveOptions,
    b: &mut Budget,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<WorkspaceBoundary> {
    let generation = o.compound_id.0.slot;
    let mut decisions = BTreeMap::new();
    if let Some(policy) = o.policy {
        if policy.compound != o.compound_id || policy.generation != generation {
            return Err(EngineError::new(
                "stale_workspace_policy",
                "resolve",
                "Decision belongs to another compound generation",
            ));
        }
        for d in &policy.decisions {
            b.indexes(1)?;
            if decisions
                .insert(&d.source, (d.on_workspace, false))
                .is_some()
            {
                return Err(EngineError::new(
                    "duplicate_workspace_source",
                    "resolve",
                    "Duplicate workspace decision",
                ));
            }
        }
    }
    let doc = DocumentGeometry::new(t, b)?;
    let mut objects = Vec::<WorkspaceObject>::new();
    let mut indexes = BTreeMap::new();
    for i in (0..t.nodes.len()).rev() {
        let kind = t.name(i);
        if !object(kind) && kind != "Page" {
            continue;
        }
        let p = path(t, i, b)?;
        let (native, reason) = if kind == "Group"
            && t.nodes[i].spread.is_some()
            && t.attr(i, "ItemTransform")
                .is_some_and(|s| s.starts_with("1 0 0 1"))
            && t.nodes[i]
                .spread
                .and_then(|s| t.attr(s, "ItemTransform"))
                .is_none_or(|s| s.starts_with("1 0 0 1 "))
        {
            let children = &t.nodes[i].children;
            b.work(children.len())?;
            let any = children.iter().any(|&c| {
                let name = t.name(c);
                !name.is_empty()
                    && !name.contains("Preference")
                    && !name.contains("Option")
                    && indexes
                        .get(&c)
                        .is_none_or(|&slot: &usize| objects[slot].native_on_workspace)
            });
            (any, GroupChildren)
        } else if kind == "Page" {
            (
                t.nodes[i].spread.is_some(),
                if t.nodes[i].spread.is_some() {
                    Inside
                } else {
                    NoSpread
                },
            )
        } else {
            doc.predicate(t, i, p, effects.workspace_tolerance_pt, b)?
        };
        if matches!(reason, NonstandardSpread | UnsupportedShape) {
            t.warning(
                i,
                "workspace_geometry_fallback",
                "Native predicate keeps unsupported geometry",
                b,
                diagnostics,
            )?;
        }
        let source = t.source(i, b)?;
        let decision = decisions.get_mut(&source).map(|(value, seen)| {
            *seen = true;
            *value
        });
        let on_workspace = decision.unwrap_or(native);
        let layout = if effects.fixed_layout {
            geometry::fixed(t, i, p, doc.pages(t.nodes[i].spread), b)?
        } else {
            None
        };
        b.records(1)?;
        b.indexes(1)?;
        indexes.insert(i, objects.len());
        objects.push(WorkspaceObject {
            node: safe(i),
            source,
            kind: b.string(kind)?,
            native_on_workspace: native,
            decision,
            reason,
            on_workspace,
            layout,
        });
    }
    if decisions.values().any(|(_, seen)| !*seen) {
        return Err(EngineError::new(
            "unknown_workspace_source",
            "resolve",
            "No workspace object has the supplied source identity",
        ));
    }
    objects.reverse();
    Ok(WorkspaceBoundary {
        compound: o.compound_id,
        generation,
        objects,
    })
}
