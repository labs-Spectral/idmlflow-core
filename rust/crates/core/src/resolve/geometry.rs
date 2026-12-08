use super::*;
pub(super) const IDENTITY: [f64; 6] = [1., 0., 0., 1., 0., 0.];
fn numbers<const N: usize>(s: &str) -> Option<[f64; N]> {
    let mut words = s.split_ascii_whitespace();
    let mut values = [0.; N];
    for v in &mut values {
        *v = words
            .next()?
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())?;
    }
    words.next().is_none().then_some(values)
}
fn coordinates<const N: usize>(
    t: &Tree,
    i: usize,
    attribute: &str,
    b: &mut Budget,
) -> Result<Option<[f64; N]>> {
    let Some(value) = t.attr(i, attribute) else {
        return Ok(None);
    };
    b.work(value.len())?;
    Ok(Some(numbers(value).ok_or_else(|| invalid(t, i))?))
}
pub(super) fn matrix(t: &Tree, i: usize, b: &mut Budget) -> Result<[f64; 6]> {
    Ok(coordinates(t, i, "ItemTransform", b)?.unwrap_or(IDENTITY))
}
fn invalid(t: &Tree, i: usize) -> EngineError {
    let mut e = EngineError::new(
        "invalid_geometry",
        "resolve",
        "Invalid native coordinates or transform",
    )
    .in_part(t.nodes[i].part);
    e.set_locator(Some(t.nodes[i].xml.locator));
    e
}
pub(super) fn bounds(t: &Tree, i: usize, b: &mut Budget) -> Result<Option<[f64; 4]>> {
    coordinates(t, i, "GeometricBounds", b)
}
#[derive(Default, Clone, Copy)]
pub(super) struct Path {
    pub count: usize,
    pub first: [f64; 2],
    pub third: [f64; 2],
    pub top_left: Option<[f64; 2]>,
}
pub(super) fn path(t: &Tree, i: usize, b: &mut Budget) -> Result<Path> {
    let mut result = Path::default();
    for j in t.descendants(i, b)? {
        if t.name(j) != "PathPointType" {
            continue;
        }
        let mut parent = t.nodes[j].parent;
        for name in [
            "PathPointArray",
            "GeometryPathType",
            "PathGeometry",
            "Properties",
        ] {
            parent = parent
                .filter(|&p| t.name(p) == name)
                .and_then(|p| t.nodes[p].parent);
        }
        if parent != Some(i) {
            continue;
        }
        let Some(point) = coordinates(t, j, "Anchor", b)? else {
            continue;
        };
        match result.count {
            0 => result.first = point,
            2 => result.third = point,
            _ => (),
        }
        result.count += 1;
        if result
            .top_left
            .is_none_or(|[x, y]| (point[1], point[0]) < (y, x))
        {
            result.top_left = Some(point);
        }
    }
    Ok(result)
}
pub(super) fn shape(name: &str) -> bool {
    matches!(
        name,
        "Rectangle" | "GraphicLine" | "Oval" | "Polygon" | "MultiStateObject"
    )
}
pub(super) fn object(name: &str) -> bool {
    shape(name) || matches!(name, "Group" | "TextFrame" | "EndnoteTextFrame")
}
fn compose([a, b, c, d, x, y]: [f64; 6], [e, f, g, h, u, v]: [f64; 6]) -> [f64; 6] {
    [
        a * e + b * g,
        a * f + b * h,
        c * e + d * g,
        c * f + d * h,
        x * e + y * g + u,
        x * f + y * h + v,
    ]
}
fn round5(n: f64) -> f64 {
    (n * 100_000. + 0.5).floor() / 100_000.
}
pub(super) fn fixed(
    t: &Tree,
    i: usize,
    path: Path,
    pages: &[usize],
    b: &mut Budget,
) -> Result<Option<FixedLayout>> {
    let Some(id) = t.attr(i, "Self") else {
        return Ok(None);
    };
    b.bytes(10 + t.name(i).len() + id.len())?;
    let mut layout = FixedLayout {
        id: format!("idml2xml_{}_{}", t.name(i).to_ascii_lowercase(), id),
        ..Default::default()
    };
    if let Some(p) = t.nodes[i].parent {
        let siblings = &t.nodes[p].children;
        b.work(siblings.len())?;
        let mut count = 0;
        let mut others = false;
        for &s in siblings {
            if s != i && shape(t.name(s)) {
                others = true;
                if s < i {
                    count += 1;
                }
            }
        }
        layout.z_index = others.then(|| safe(count + 1));
    }
    if !matches!(t.name(i), "TextFrame" | "Rectangle") || path.count < 3 {
        return Ok(Some(layout));
    }
    let mut current = Some(i);
    let mut chained = IDENTITY;
    while let Some(n) = current {
        b.work(1)?;
        chained = compose(chained, matrix(t, n, b)?);
        current = t.nodes[n].parent;
    }
    let [a, bb, c, d, x, y] = chained;
    let [u, v] = path.first;
    let left = round5(a * u + c * v + x);
    let top = round5(bb * u + d * v + y);
    layout.width = Some(path.third[0] - u);
    layout.height = Some(path.third[1] - v);
    let angle = a.acos().to_degrees();
    let rotation = round5(if bb > 0. { angle } else { 360. - angle });
    if rotation.is_finite() && rotation != 360. {
        layout.rotation_degrees = Some(rotation);
    }
    let Some(spread) = t.nodes[i].spread else {
        return Ok(Some(layout));
    };
    let spread_transform = matrix(t, spread, b)?;
    b.work(pages.len())?;
    let mut min = None;
    let mut chosen = None;
    for &page in pages {
        let Some(bounds) = bounds(t, page, b)? else {
            continue;
        };
        let transform = matrix(t, page, b)?;
        let x_left = spread_transform[4] + transform[4];
        let page_info = (page, x_left, transform[5], bounds);
        if min.is_none_or(|(_, min_x, _, _)| x_left < min_x) {
            min = Some(page_info);
        }
        if chosen.is_none() && (pages.len() == 1 || (left >= x_left && left < x_left + bounds[3])) {
            chosen = Some(page_info);
        }
    }
    if let Some((page, x_left, page_y, bounds)) = chosen.or(min.filter(|(_, x, _, _)| left < *x)) {
        layout.page = Some(safe(page));
        layout.left = Some(left - bounds[1] - x_left.min(0.));
        layout.top = Some(top - spread_transform[5] + page_y + bounds[2]);
    }
    if ![layout.left, layout.top, layout.width, layout.height]
        .into_iter()
        .flatten()
        .all(f64::is_finite)
        || !chained.into_iter().all(f64::is_finite)
    {
        return Err(invalid(t, i));
    }
    Ok(Some(layout))
}
