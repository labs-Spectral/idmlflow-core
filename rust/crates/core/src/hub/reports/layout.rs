// Layout and text adapted from transpect.io Statistics.xsl, X071. See data/fontmaps/LICENSE-idml2xml.md.
use super::*;
pub(super) fn render(
    index: &Index,
    ctx: &SourceContext,
    instant: Option<&str>,
    w: &mut Writer,
    budget: &mut Budget,
    summary: Summary,
) -> Result<()> {
    let Summary {
        usage,
        tag_usage,
        masters,
        pages,
        primary_languages,
        multicol,
        images,
        levels,
        rotated,
        plain,
    } = summary;
    let source = index.source;
    w.raw("<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\"><head><title>Summary of ")?;
    if let Some(base) = &ctx.basename {
        w.text(base)?;
        w.raw(".idml")?;
    }
    w.raw("</title><style xmlns=\"\" type=\"text/css\">\n      /**/\n        table {width:96%; padding-left:0.5em;}\n        thead th, tfoot td {background-color:#CCC;}\n        th, td {vertical-align:top; text-align:left; border-bottom:1px solid #CCC;}\n        tfoot td {text-align:center;}\n        .middle {text-align:center;}\n        th.position, td.position {text-align:right; max-width:0.25em; color:#555; padding-right:0.5em;}\n        td.position {font-weight:normal;}\n        .supercap {color:#FFF; background-color:#000; text-align:center;}\n      /**/\n      </style></head><body><h1>Table of Content</h1><ul><li><a href=\"#structdata\">Structure objects and summary</a></li><li>Styles</li><ul><li><a href=\"#parastyles\">Paragraphs</a></li><li><a href=\"#charstyles\">Characters</a></li><li><a href=\"#tabstyles\">Tables</a></li><li><a href=\"#objstyles\">Objects</a></li></ul><li><a href=\"#tags\">Tags</a></li><li><a href=\"#mapping\">Mapping</a></li><ul><li><a href=\"#importmap\">ImportMap</a></li><li><a href=\"#exportmap\">ExportMap</a></li></ul><li><a href=\"#images\">Images</a></li><li><a href=\"#fonts\">Fonts</a></li></ul><h1 id=\"structdata\">Structure objects and summary</h1><table><thead><tr><th>Key</th><th>Value</th></tr></thead><tbody>")?;
    if primary_languages == 1 {
        w.raw("<tr><th>Primary language (Sublanguage)</th><td>")?;
        w.text(clean(index.first("Language", "PrimaryLanguageName")))?;
        w.raw(" (")?;
        w.text(clean(index.first("Language", "SublanguageName")))?;
        w.raw(")</td></tr>")?;
    }
    w.raw("<tr><th>Pages\n\t          <br></br>Master spreads (pages)\n\t\t  <br></br> – Names (usage)")?;
    for _ in index.ids("MasterSpread") {
        w.raw("<br></br>")?;
    }
    w.raw("\n\t          Spreads\n\t          <br></br>Stories\n\t          <br></br>Textframes\n\t      </th><td>")?;
    w.raw(&pages.to_string())?;
    w.raw("<br></br>")?;
    w.raw(&format!(
        "{} ({})",
        index.count("MasterSpread"),
        index.count("Page") - pages
    ))?;
    w.raw("<br></br>")?;
    for &i in index.ids("MasterSpread") {
        w.text(&format!(
            " - {} ({})",
            index.attr(i, "Name"),
            masters.get(index.attr(i, "Self")).unwrap_or(&0)
        ))?;
        w.raw("<br></br>")?;
    }
    w.raw(&index.count("Spread").to_string())?;
    w.raw("<br></br>")?;
    w.raw(&index.count("Story").to_string())?;
    w.raw("<br></br>")?;
    w.raw(&index.count("TextFrame").to_string())?;
    w.raw("</td></tr><tr><th>Document dimension</th><td>")?;
    dimension(index, "Width", w)?;
    w.raw("<br></br>")?;
    dimension(index, "Height", w)?;
    w.raw("</td></tr><tr><th>Multi-Columns</th><td>")?;
    w.raw(if multicol { "yes" } else { "no" })?;
    w.raw("</td></tr><tr><th>Tables</th><td>")?;
    w.raw(&index.count("Table").to_string())?;
    w.raw(" (\n              ")?;
    w.raw(&format!(
        "ø {} Rows and ø {} Columns",
        ratio(index.count("Row"), index.count("Table").max(1)),
        ratio(index.count("Column"), index.count("Table").max(1))
    ))?;
    w.raw(")</td></tr><tr><th>Images (linked)<br></br> – EPS<br></br> – PDF<br></br> – WMF<br></br> – Image</th><td>")?;
    w.raw(&images[0].to_string())?;
    w.raw(" (")?;
    w.raw(&images[1].to_string())?;
    w.raw(")<br></br>")?;
    w.raw(&images[2].to_string())?;
    w.raw("<br></br>")?;
    w.raw(&images[3].to_string())?;
    w.raw("<br></br>")?;
    w.raw(&images[4].to_string())?;
    w.raw("<br></br>")?;
    w.raw(&images[5].to_string())?;
    w.raw("</td></tr><tr><th>Paragraphs</th><td>")?;
    w.raw(&index.count("ParagraphStyleRange").to_string())?;
    w.raw("</td></tr><tr><th>Character style ranges</th><td>")?;
    w.raw(&index.count("CharacterStyleRange").to_string())?;
    w.raw("</td></tr><tr><th>Footnotes</th><td>")?;
    w.raw(&index.count("Footnote").to_string())?;
    w.raw("</td></tr><tr><th>Hyperlinks</th><td>")?;
    w.raw(
        &(index.count("HyperlinkTextSource") + index.count("HyperlinkTextDestination")).to_string(),
    )?;
    w.raw("</td></tr><tr><th>Indexterms, occurence as unit (sum incl. subentries)<br></br> – Primary<br></br> – Secondary<br></br> – Tertiary<br></br> – Quaternary</th><td>")?;
    w.raw(&index.count("PageReference").to_string())?;
    w.raw(" (")?;
    w.raw(&levels.iter().sum::<usize>().to_string())?;
    w.raw(")<br></br>")?;
    w.raw(&levels[0].to_string())?;
    w.raw("<br></br>")?;
    w.raw(&levels[1].to_string())?;
    w.raw("<br></br>")?;
    w.raw(&levels[2].to_string())?;
    w.raw("<br></br>")?;
    w.raw(&levels[3].to_string())?;
    w.raw("<br></br></td></tr><tr><th>Notes</th><td>")?;
    w.raw(&index.count("Note").to_string())?;
    w.raw("</td></tr><tr><th><a href=\"#tags\">XML elements</a></th><td>")?;
    w.raw(&index.count("XMLElement").to_string())?;
    w.raw(" ( ø ")?;
    w.raw(&ratio(
        index.count("XMLElement"),
        index.count("XMLAttribute") + 1,
    ))?;
    w.raw(" attributes)</td></tr><tr><th>Embedded/linked objects</th><td>")?;
    w.raw(&index.count("DataSourceFile").to_string())?;
    w.raw("</td></tr><tr><th>Rotated elements (e.g. images)</th><td>")?;
    w.raw(&format!("{} of {} total", rotated, plain))?;
    w.raw("</td></tr><tr><th>Document users</th><td>")?;
    for &i in index.ids("DocumentUser") {
        if let Some(v) = source.attr(i, "UserName") {
            w.text(clean(v))?;
            w.raw(", ")?;
        }
    }
    w.raw("</td></tr></tbody></table><h1>Styles</h1><table><thead><tr><th id=\"parastyles\" class=\"supercap\">Paragraph Style</th><th id=\"charstyles\" class=\"supercap\">Character Style</th></tr></thead><tbody><tr><td><table><thead><tr><th>Name</th><th>Used in stories</th></tr></thead><tbody>")?;
    for &i in index.ids("ParagraphStyle") {
        w.raw("<tr><th>")?;
        w.text(clean(index.attr(i, "Name")))?;
        w.raw("</th><td>")?;
        w.raw(
            &usage
                .get(&("ParagraphStyle", index.attr(i, "Name")))
                .unwrap_or(&0)
                .to_string(),
        )?;
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table></td><td><table><thead><tr><th>Name</th><th>Used in stories</th></tr></thead><tbody>")?;
    for &i in index.ids("CharacterStyle") {
        w.raw("<tr><th>")?;
        w.text(clean(index.attr(i, "Name")))?;
        w.raw("</th><td>")?;
        w.raw(
            &usage
                .get(&("CharacterStyle", index.attr(i, "Name")))
                .unwrap_or(&0)
                .to_string(),
        )?;
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table></td></tr></tbody></table><table><thead><tr><th id=\"tabstyles\" class=\"supercap\">Table Style</th><th id=\"objstyles\" class=\"supercap\">Object Style</th></tr></thead><tr><td><table><thead><tr><th>Name</th><th>Used in stories</th></tr></thead><tbody>")?;
    for &i in index.ids("TableStyle") {
        w.raw("<tr><th>")?;
        w.text(clean(index.attr(i, "Name")))?;
        w.raw("</th><td>")?;
        w.raw(
            &usage
                .get(&("TableStyle", index.attr(i, "Name")))
                .unwrap_or(&0)
                .to_string(),
        )?;
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table></td><td><table><thead><tr><th>Name</th><th>Used in stories</th></tr></thead><tbody>")?;
    for &i in index.ids("ObjectStyle") {
        w.raw("<tr><th>")?;
        w.text(clean(index.attr(i, "Name")))?;
        w.raw("</th><td>")?;
        w.raw(
            &usage
                .get(&("ObjectStyle", index.attr(i, "Name")))
                .unwrap_or(&0)
                .to_string(),
        )?;
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table></td></tr></table><h1 id=\"tags\">Tags</h1><table><thead><tr><th class=\"position\"></th><th>Tagname</th><th class=\"middle\">Color</th><th class=\"middle\">Used</th></tr></thead><tbody>")?;
    for (pos, &i) in index.ids("XMLTag").iter().enumerate() {
        let color = index.tag_color(i, budget)?;
        w.raw("<tr><td class=\"position\">")?;
        w.raw(&(pos + 1).to_string())?;
        w.raw("</td><th>")?;
        w.text(index.attr(i, "Name"))?;
        w.raw("</th><td class=\"middle\"")?;
        w.attr("style", &format!("background-color: {color};"))?;
        w.raw(">")?;
        w.text(&color)?;
        w.raw("</td><td class=\"middle\">")?;
        w.raw(
            &tag_usage
                .get(index.attr(i, "Name"))
                .unwrap_or(&0)
                .to_string(),
        )?;
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table><h1 id=\"mapping\">Mapping</h1><table><thead><tr><th id=\"importmap\" class=\"supercap\">ImportMap</th><th id=\"exportmap\" class=\"supercap\">ExportMap</th></tr></thead><tr><td><table><thead><tr><th>Tagname</th><th>Stylename</th></tr></thead><tbody>")?;
    for &i in index.ids("XMLImportMap") {
        w.raw("<tr><th>")?;
        w.text(
            index
                .attr(i, "MarkupTag")
                .split_once("XMLTag/")
                .map_or(index.attr(i, "MarkupTag"), |(_, v)| v),
        )?;
        w.raw("</th><td>")?;
        w.text(index.attr(i, "MappedStyle"))?;
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table></td><td><table><thead><tr><th>Tagname</th><th>Stylename</th></tr></thead><tbody>")?;
    for &i in index.ids("XMLExportMap") {
        w.raw("<tr><th>")?;
        w.text(
            index
                .attr(i, "MarkupTag")
                .split_once("XMLTag/")
                .map_or(index.attr(i, "MarkupTag"), |(_, v)| v),
        )?;
        w.raw("</th><td>")?;
        w.text(index.attr(i, "MappedStyle"))?;
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table></td></tr></table><h1 id=\"images\">Images</h1><table><thead><tr><th></th></tr></thead><tbody>")?;
    for _ in index.ids("Image") {
        w.raw("<tr><td></td></tr>")?;
    }
    w.raw("</tbody></table><h1 id=\"fonts\">Fonts</h1><table><thead><tr><th>Fontfamily</th><th>Font</th></tr></thead><tbody>")?;
    for &i in index.ids("FontFamily") {
        w.raw("<tr><th>\"")?;
        w.text(clean(index.attr(i, "Name")))?;
        w.raw("\"</th><td>")?;
        for i in (i + 1..source.end[i]).filter(|&i| source.name(i) == "Font") {
            let full = index.attr(i, "FullName");
            w.text(clean(if full.is_empty() {
                index.attr(i, "Name")
            } else {
                full
            }))?;
            w.raw("<br></br>")?;
        }
        w.raw("</td></tr>")?;
    }
    w.raw("</tbody></table><p>")?;
    if let Some(base) = &ctx.basename {
        w.raw("File: ")?;
        w.text(base)?;
        w.raw(".idml")?;
    }
    w.raw("<br></br>")?;
    if let Some(time) = instant {
        w.raw("Date: ")?;
        w.raw(&display_date(time))?;
    }
    w.raw("<br></br>")?;
    if let Some(time) = instant {
        w.raw("Timestamp: ")?;
        w.text(time)?;
    }
    w.raw("</p></body></html>")?;
    Ok(())
}
