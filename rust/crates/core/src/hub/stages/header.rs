//! Shared package metadata retained on the sorted and tagged expert outputs.
use super::*;
pub(super) fn root_attrs(s: &Source, tagged: bool, b: &mut Budget) -> Result<Attrs> {
    b.charge(s.xml.len())?;
    let first = |name: &str, k: &str| {
        (0..s.xml.len())
            .filter(|&i| s.name(i) == name)
            .find_map(|i| s.attr(i, k).filter(|v| !v.is_empty()))
    };
    let mut a = attrs(&[
        ("xml:base", "idml:/designmap.xml"),
        ("TOCStyle_Title", first("TOCStyle", "Title").unwrap_or("")),
    ]);
    if let Some(n) = first("ChapterNumberPreference", "ChapterNumber") {
        a.insert("ChapterNumber".into(), n.into());
    }
    if tagged
        && let Some((i, _)) = s
            .xml
            .iter()
            .enumerate()
            .find(|(i, _)| s.name(*i) == "Spread")
        && let Some(&page) = s.children[i].iter().find(|&&i| s.name(i) == "Page")
        && let Some((width, _, margins)) = page_geometry(s, page, b)?
    {
        a.insert(
            "TypeAreaWidth".into(),
            (width - margins[1] - margins[3]).to_string(),
        );
    }
    Ok(a)
}
fn page_geometry(s: &Source, page: usize, b: &mut Budget) -> Result<Option<(f64, f64, [f64; 4])>> {
    b.charge(s.xml.len())?;
    let mut bounds = s
        .attr(page, "GeometricBounds")
        .unwrap_or("")
        .split_ascii_whitespace()
        .map(str::parse::<f64>);
    let (Some(Ok(y1)), Some(Ok(x1)), Some(Ok(y2)), Some(Ok(x2))) =
        (bounds.next(), bounds.next(), bounds.next(), bounds.next())
    else {
        return Ok(None);
    };
    let mut margins = [0.; 4];
    for (j, key) in ["Top", "Right", "Bottom", "Left"].iter().enumerate() {
        let local = s.children[page]
            .iter()
            .copied()
            .find(|&i| {
                s.name(i)
                    == if matches!(j, 1 | 2) {
                        "MarginPreferenceMargin"
                    } else {
                        "MarginPreference"
                    }
            })
            .and_then(|i| s.attr(i, key));
        let margin = local.or_else(|| {
            (0..s.xml.len())
                .filter(|&i| s.name(i) == "MarginPreference")
                .find_map(|i| s.attr(i, key))
        });
        let Some(v) = margin.and_then(|v| v.parse::<f64>().ok()) else {
            return Ok(None);
        };
        margins[j] = v;
    }
    Ok(Some((x2 - x1, y2 - y1, margins)))
}
pub(super) fn write(
    c: &CompoundDocument,
    sorted: &ResolvedSource,
    p: &Package,
    s: &Source,
    tagged: bool,
    w: &mut Writer,
    b: &mut Budget,
) -> Result<()> {
    let root = s
        .xml
        .iter()
        .position(|x| x.element_name().is_some_and(|q| q.local == "Document"))
        .ok_or_else(|| invalid("Missing document root"))?;
    if !tagged {
        w.raw("<idml2xml:namespaces>")?;
        let mut names = BTreeSet::new();
        for (prefix, uri) in (0..s.xml.len())
            .filter(|&i| s.name(i) == "XMLAttribute")
            .filter_map(|i| {
                Some((
                    s.attr(i, "Name")?.strip_prefix("xmlns:")?,
                    s.attr(i, "Value")?,
                ))
            })
            .chain([
                ("idml2xml", IDML),
                ("aid", AID),
                ("aid5", AID5),
                ("ac", "http://ns.acolada.de/InDesignPlugIn/1.0/"),
            ])
        {
            if names.insert(uri) {
                w.open("ns")?;
                w.attr("short", prefix)?;
                w.attr("space", uri)?;
                w.raw("/>")?;
            }
        }
        w.close("idml2xml:namespaces")?;
        sidebars(s, w, b)?;
    }
    for kind in ["Graphic", "Styles", "Preferences"] {
        for &i in &s.children[root] {
            if s.xml[i]
                .element_name()
                .is_some_and(|q| q.namespace.as_deref() == Some(PACKAGING) && q.local == kind)
            {
                source_range(c, p, s, i..s.end[i], w, b)?;
            }
        }
    }
    let groups: &[(&str, &[&str])] = if tagged {
        &[
            ("layers", &["Layer"]),
            ("endnotes", &["EndnoteOption"]),
            (
                "hyper",
                &[
                    "HyperlinkPageDestination",
                    "HyperlinkURLDestination",
                    "Hyperlink",
                    "HyperlinkPageItemSource",
                ],
            ),
            ("indexterms", &[]),
            ("lang", &["Language"]),
            ("cond", &["Condition"]),
            ("numbering", &["NumberingList"]),
            ("tags", &["Tags"]),
        ]
    } else {
        &[
            (
                "hyper",
                &[
                    "HyperlinkPageDestination",
                    "HyperlinkURLDestination",
                    "Hyperlink",
                    "HyperlinkPageItemSource",
                ],
            ),
            ("lang", &["Language"]),
            ("cond", &["Condition"]),
            ("index", &["Index"]),
            ("numbering", &["NumberingList"]),
            ("endnotes", &["EndnoteOption"]),
            ("tags", &["Tags"]),
            ("layers", &["Layer"]),
            ("backingstory", &[]),
        ]
    };
    for &(kind, names) in groups {
        let q = format!("idml2xml:{kind}");
        w.start(&q, &Attrs::new())?;
        for &i in &s.children[root] {
            if let Some(n) = s.xml[i].element_name()
                && names.contains(&n.local.as_str())
                && n.namespace.as_deref()
                    == if n.local == "Tags" {
                        Some(PACKAGING)
                    } else {
                        None
                    }
            {
                source_range(c, p, s, i..s.end[i], w, b)?;
            }
        }
        if kind == "indexterms" {
            write_index(s, sorted, w, b)?;
        }
        if kind == "backingstory" {
            for i in &sorted.backing_stories {
                let i = i.get() as usize;
                source_range(c, p, s, i..s.end[i], w, b)?;
            }
        }
        w.close(&q)?;
    }
    Ok(())
}
fn sidebars(s: &Source, w: &mut Writer, b: &mut Budget) -> Result<()> {
    let mut page_no = 0;
    for (j, i) in (0..s.xml.len())
        .filter(|&i| s.name(i) == "Spread")
        .enumerate()
    {
        w.open("idml2xml:sidebar")?;
        w.attr("remap", "Spread")?;
        w.attr("xml:id", &format!("idml2xml_spread_{}", j + 1))?;
        w.raw(">")?;
        for (k, &n) in s.children[i]
            .iter()
            .filter(|&&n| {
                matches!(
                    s.name(n),
                    "Page"
                        | "TextFrame"
                        | "EndnoteTextFrame"
                        | "Group"
                        | "Rectangle"
                        | "Polygon"
                        | "Oval"
                        | "MultiStateObject"
                        | "GraphicLine"
                )
            })
            .enumerate()
        {
            w.open("anchor")?;
            w.attr(
                "idml2xml:id",
                &format!("idml2xml_spread{}_item{}", j + 1, k + 1),
            )?;
            w.attr(
                "idml2xml:condition",
                &format!(
                    "idml2xml_{}_{}",
                    s.name(n).to_lowercase(),
                    s.attr(n, "Self").unwrap_or("")
                ),
            )?;
            w.raw("/>")?;
        }
        w.close("idml2xml:sidebar")?;
        for &page in s.children[i].iter().filter(|&&i| s.name(i) == "Page") {
            page_no += 1;
            let id = s.attr(page, "Self").unwrap_or("");
            w.open("idml2xml:sidebar")?;
            w.attr("remap", "Page")?;
            w.attr("Self", id)?;
            w.attr("idml2xml:pos-in-book", s.attr(page, "Name").unwrap_or(""))?;
            w.attr("idml2xml:pos-in-doc", &page_no.to_string())?;
            w.attr("idml2xml:id", &format!("idml2xml_page_{id}"))?;
            if let Some((width, height, m)) = page_geometry(s, page, b)? {
                w.attr("idml2xml:width", &format!("{width}pt"))?;
                w.attr("idml2xml:height", &format!("{height}pt"))?;
                w.attr(
                    "idml2xml:margin",
                    &format!("{}pt {}pt {}pt {}pt", m[0], m[1], m[2], m[3]),
                )?;
            }
            w.raw("/>")?;
        }
    }
    Ok(())
}

fn write_index(s: &Source, sorted: &ResolvedSource, w: &mut Writer, b: &mut Budget) -> Result<()> {
    let terms = references::index_terms(s, sorted, true, b)?;
    let mut flags = BTreeMap::<_, BTreeSet<_>>::new();
    for edge in &sorted.reference_graph.edges {
        if let Some(owner) = edge.owner
            && matches!(edge.usage, ReferenceUse::See | ReferenceUse::SeeAlso)
        {
            b.charge(48)?;
            flags
                .entry(owner)
                .or_default()
                .insert(if edge.usage == ReferenceUse::See {
                    "has-see"
                } else {
                    "has-seealso"
                });
        }
    }
    for t in &terms {
        let mut a = Attrs::new();
        if let Some(at) = t.placement {
            if let Some(key) = s.attr(t.source_node.get() as usize, "Self") {
                b.charge(96 + key.len())?;
                a.insert("page-reference".into(), key.into());
            }
            let mut j = Some(at);
            while let Some(i) = j {
                b.charge(1)?;
                let node = &sorted.ordered_nodes[i.get() as usize];
                j = node.parent;
                if s.name(node.node.get() as usize) == "Story"
                    && j.is_some_and(|p| {
                        s.name(sorted.ordered_nodes[p.get() as usize].node.get() as usize)
                            == "TextFrame"
                    })
                    && let Some(id) = s.attr(node.node.get() as usize, "Self")
                {
                    b.charge(96 + id.len())?;
                    a.insert("in-embedded-story".into(), id.into());
                    break;
                }
            }
        }
        if let Some(names) = t.levels.last().and_then(|n| flags.get(n)) {
            for &name in names {
                a.insert(name.into(), String::new());
            }
        }
        index_terms::write(s, t, &a, w)?;
    }
    Ok(())
}
