//! X071 Statistics over the composed source. No host clock, URI access or stylesheet evaluation.
use super::{serialize::*, *};
mod layout;
struct Index<'a> {
    source: &'a Source<'a>,
    names: BTreeMap<&'a str, Vec<usize>>,
}
impl Index<'_> {
    fn ids(&self, n: &str) -> &[usize] {
        self.names.get(n).map_or(&[], Vec::as_slice)
    }
    fn count(&self, n: &str) -> usize {
        self.ids(n).len()
    }
    fn attr(&self, i: usize, k: &str) -> &str {
        self.source.attr(i, k).unwrap_or("")
    }
    fn first(&self, n: &str, k: &str) -> &str {
        self.ids(n)
            .iter()
            .find_map(|&i| self.source.attr(i, k))
            .unwrap_or("")
    }
    fn tag_color(&self, i: usize, b: &mut Budget) -> Result<String> {
        for j in i + 1..self.source.end[i] {
            b.charge(1)?;
            if self.source.name(j) == "TagColor" {
                return self.source.text(j, b);
            }
        }
        Ok(String::new())
    }
}
struct Summary<'a> {
    usage: BTreeMap<(&'a str, &'a str), usize>,
    tag_usage: BTreeMap<&'a str, usize>,
    masters: BTreeMap<&'a str, usize>,
    pages: usize,
    primary_languages: usize,
    multicol: bool,
    images: [usize; 6],
    levels: [usize; 4],
    rotated: usize,
    plain: usize,
}
fn clean(v: &str) -> &str {
    v.split_once("$ID/").map_or(v, |(_, s)| s)
}
fn ratio(n: usize, d: usize) -> String {
    let d = d as u128;
    let scale = 10_u128.pow(18);
    let scaled = (n as u128 * scale + d / 2) / d;
    let v = format!("{}.{:018}", scaled / scale, scaled % scale);
    v.trim_end_matches('0').trim_end_matches('.').into()
}
fn dimension(index: &Index, dim: &str, w: &mut Writer) -> Result<()> {
    let v = index.first("DocumentPreference", &format!("Page{dim}"));
    let mm = v
        .parse::<f64>()
        .map(|n| (n * 0.353).trunc().to_string())
        .unwrap_or_default();
    w.text(&format!(
        "{dim}: ≈ {mm} mm ≈ {} Pt",
        v.split('.').next().unwrap_or("")
    ))
}
fn display_date(v: &str) -> String {
    format!(
        "{}-{}-{}",
        &v[..4],
        v[5..7].parse::<u8>().unwrap(),
        v[8..10].parse::<u8>().unwrap()
    )
}
pub(crate) fn valid_instant(v: &str) -> bool {
    if !v.is_ascii() || v.len() < 20 || v.len() > 30 || !v.ends_with('Z') {
        return false;
    }
    let d = v.as_bytes();
    for (i, ch) in [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')] {
        if d[i] != ch {
            return false;
        }
    }
    if (d[19] == b'Z' && d.len() != 20)
        || d[19] != b'Z'
            && !(d[19] == b'.' && d.len() > 21 && d[20..d.len() - 1].iter().all(u8::is_ascii_digit))
    {
        return false;
    }
    let num = |i: usize, j: usize| {
        d[i..j]
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| v[i..j].parse::<u32>().ok())
            .flatten()
    };
    let (Some(y), Some(m), Some(day), Some(h), Some(min), Some(sec)) = (
        num(0, 4),
        num(5, 7),
        num(8, 10),
        num(11, 13),
        num(14, 16),
        num(17, 19),
    ) else {
        return false;
    };
    let days = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    y > 0 && day > 0 && day <= days && h < 24 && min < 60 && sec < 60
}
pub(crate) fn statistics(
    c: &CompoundDocument,
    p: &Package,
    ctx: &SourceContext,
    instant: Option<&str>,
    w: &mut Writer,
) -> Result<()> {
    let mut budget = Budget(p.metadata.limits.max_artifact_bytes.get());
    let source = Source::new(c, p, &mut budget)?;
    let mut index = Index {
        source: &source,
        names: BTreeMap::new(),
    };
    let mut usage = BTreeMap::new();
    let mut tag_usage = BTreeMap::new();
    let mut masters = BTreeMap::new();
    let mut pages = vec![];
    let mut primary_languages = 0;
    let mut story_end = 0;
    let mut rotated = 0;
    let mut plain = 0;
    let mut multicol = false;
    let mut images = [0; 6];
    let mut levels = [0; 4];
    for (i, n) in source.xml.iter().enumerate() {
        budget.charge(256)?;
        let name = source.name(i);
        index.names.entry(name).or_default().push(i);
        let parent = c.nodes[i].parent.map(|p| source.name(p.get() as usize));
        if name == "Page" && parent != Some("MasterSpread") {
            pages.push(i);
            if let Some(v) = source.attr(i, "AppliedMaster") {
                *masters.entry(v).or_insert(0) += 1;
            }
        }
        if n.element_name()
            .is_some_and(|q| q.namespace.as_deref() == Some(PACKAGING) && q.local == "Story")
        {
            story_end = source.end[i];
        }
        if i < story_end {
            for (k, owner, style) in [
                (
                    "AppliedParagraphStyle",
                    "ParagraphStyleRange",
                    "ParagraphStyle",
                ),
                (
                    "AppliedCharacterStyle",
                    "CharacterStyleRange",
                    "CharacterStyle",
                ),
                ("AppliedTableStyle", "Table", "TableStyle"),
                ("AppliedObjectStyle", "", "ObjectStyle"),
            ] {
                if (owner.is_empty() || name == owner)
                    && let Some((prefix, id)) = source.attr(i, k).and_then(|s| s.split_once('/'))
                    && prefix == style
                {
                    *usage.entry((style, id)).or_insert(0) += 1;
                }
            }
        }
        if let Some(v) = source.attr(i, "ItemTransform") {
            if v.starts_with("1 0 0") {
                plain += 1;
            } else {
                rotated += 1;
            }
        }
        primary_languages += usize::from(source.attr(i, "PrimaryLanguageName").is_some());
        multicol |= source
            .attr(i, "ColumnCount")
            .and_then(|v| v.parse::<i64>().ok())
            .is_some_and(|v| v > 1);
        if name == "XMLElement"
            && let Some(tag) = source
                .attr(i, "MarkupTag")
                .and_then(|v| v.strip_prefix("XMLTag/"))
        {
            *tag_usage.entry(tag).or_insert(0) += 1;
        }
        if name == "PageReference" {
            let count = source
                .attr(i, "ReferencedTopic")
                .unwrap_or("")
                .matches("Topicn")
                .count()
                .min(4);
            for l in &mut levels[..count] {
                *l += 1;
            }
        }
        if matches!(name, "Rectangle" | "Polygon" | "Oval" | "GraphicLine") {
            images[0] += 1;
            budget.charge(source.end[i] - i)?;
            images[1] +=
                usize::from((i + 1..source.end[i]).any(|j| {
                    source.name(j) == "Link" && source.attr(j, "LinkResourceURI").is_some()
                }));
            for (k, kind) in ["EPS", "PDF", "WMF", "Image"].iter().enumerate() {
                images[2 + k] +=
                    usize::from(source.children[i].iter().any(|&j| source.name(j) == *kind));
            }
        }
    }
    let summary = Summary {
        usage,
        tag_usage,
        masters,
        pages: pages.len(),
        primary_languages,
        multicol,
        images,
        levels,
        rotated,
        plain,
    };
    layout::render(&index, ctx, instant, w, &mut budget, summary)
}
