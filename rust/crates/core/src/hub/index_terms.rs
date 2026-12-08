use super::{serialize::Writer, *};
pub(super) fn write(s: &Source, t: &HubIndexTerm, header: &Attrs, w: &mut Writer) -> Result<()> {
    w.open("indexterm")?;
    for (k, v) in header {
        w.attr(k, v)?;
    }
    w.attr("xml:id", &t.id)?;
    let role = t.page_number_role;
    let unplaced = t.placement.is_none();
    if unplaced || role.is_some() {
        let r = [unplaced.then_some("hub:not-placed-on-page"), role]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        w.attr("role", &r)?;
    }
    if let Some(page) = &t.page_number {
        w.attr("pagenum", page)?;
    }
    w.raw(">")?;
    for (i, j) in t.levels.iter().enumerate() {
        let name = [
            "primary",
            "secondary",
            "tertiary",
            "quaternary",
            "quinary",
            "senary",
            "septenary",
            "octonary",
            "nonary",
            "denary",
        ]
        .get(i)
        .copied()
        .unwrap_or("level");
        w.open(name)?;
        if let Some(v) = s
            .attr(j.get() as usize, "SortOrder")
            .filter(|s| !s.is_empty())
        {
            w.attr("sortas", v)?;
        }
        w.raw(">")?;
        w.text(s.attr(j.get() as usize, "Name").unwrap_or(""))?;
        w.close(name)?;
    }
    for cross in &t.cross_references {
        let tag = if cross.usage == ReferenceUse::See {
            "see"
        } else {
            "seealso"
        };
        w.open(tag)?;
        if let Some(l) = &cross.linkend {
            w.attr("linkend", l)?;
        }
        w.raw(">")?;
        w.text(&cross.text)?;
        w.close(tag)?;
    }
    w.close("indexterm")
}
