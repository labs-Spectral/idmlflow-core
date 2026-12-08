use super::*;
use crate::hub::serialize::{Writer, check_xml};
use std::io::Write;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

pub(super) const MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";
const CONTENT: &str = concat!(
    "<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\"",
    " xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\"",
    " xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" office:version=\"1.3\">",
    "<office:body><office:spreadsheet>"
);
const MANIFEST: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
    "<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\"",
    " manifest:version=\"1.3\">",
    "<manifest:file-entry manifest:full-path=\"/\"",
    " manifest:media-type=\"application/vnd.oasis.opendocument.spreadsheet\" manifest:version=\"1.3\"/>",
    "<manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>",
    "</manifest:manifest>"
);
const FIRST_COLUMNS: [&str; 5] = ["name", "role", "applied_to", "native-name", "remap"];

enum Row<'a> {
    Style(&'a CatalogStyle),
    Override(&'a CatalogOverride),
}

impl Row<'_> {
    fn signature(&self) -> &PropertySignature {
        match self {
            Self::Style(style) => &style.signature,
            Self::Override(rule) => &rule.signature,
        }
    }

    fn value(&self, column: &str) -> &str {
        match (self, column) {
            (Self::Style(style), "name") => &style.projected_role,
            (Self::Override(rule), "role") => &rule.role,
            _ => self
                .signature()
                .iter()
                .find(|(key, _)| key == column)
                .map(|(_, value)| value.as_str())
                .unwrap_or_default(),
        }
    }
}

struct Workbook {
    xml: Writer,
}

impl Workbook {
    fn text(&mut self, text: &str) -> Result<(), EngineError> {
        let mut start = 0;
        for (index, ch) in text.char_indices() {
            let markup = match ch {
                ' ' => "<text:s/>",
                '\t' => "<text:tab/>",
                '\n' => "<text:line-break/>",
                _ => continue,
            };
            self.xml.text(&text[start..index])?;
            self.xml.raw(markup)?;
            start = index + ch.len_utf8();
        }
        self.xml.text(&text[start..])
    }

    fn cell(
        &mut self,
        value: &str,
        applied_to: Option<&BTreeSet<String>>,
    ) -> Result<(), EngineError> {
        self.xml
            .raw("<table:table-cell office:value-type=\"string\"><text:p>")?;
        if let Some(roles) = applied_to {
            for (i, r) in roles.iter().enumerate() {
                if i != 0 {
                    self.text(", ")?;
                }
                self.text(r)?;
            }
        } else {
            self.text(value)?;
        }
        self.xml.raw("</text:p></table:table-cell>")
    }

    fn sheet(&mut self, name: &str, rows: &[Row<'_>]) -> Result<(), EngineError> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut columns = BTreeSet::new();
        for row in rows {
            for (column, _) in row.signature() {
                columns.insert(column.as_str());
            }
            match row {
                Row::Style(_) => {
                    columns.insert("name");
                }
                Row::Override(_) => {
                    columns.extend(["role", "applied_to"]);
                }
            }
        }
        let mut ordered = vec![];
        for column in FIRST_COLUMNS {
            if columns.remove(column) {
                ordered.push(column);
            }
        }
        let mut rest: Vec<_> = columns.into_iter().collect();
        rest.sort_by(|a, b| natural_cmp(a, b));
        ordered.extend(rest);
        self.xml.open("table:table")?;
        self.xml.attr("table:name", name)?;
        self.xml.raw("><table:table-column")?;
        self.xml
            .attr("table:number-columns-repeated", &ordered.len().to_string())?;
        self.xml.raw("/><table:table-row>")?;
        for column in &ordered {
            self.cell(column, None)?;
        }
        self.xml.close("table:table-row")?;

        for row in rows {
            self.xml.raw("<table:table-row>")?;
            for column in &ordered {
                let applied_to = match row {
                    Row::Override(rule) if *column == "applied_to" => Some(&rule.base_roles),
                    _ => None,
                };
                self.cell(row.value(column), applied_to)?;
            }
            self.xml.close("table:table-row")?;
        }
        self.xml.close("table:table")
    }
}

fn archive_content(writer: &mut Output, content: &[u8]) -> zip::result::ZipResult<()> {
    // A seekable writer fills in the local CRC and sizes. Calc's ODS reader
    // rejects the same entries when they use streaming data descriptors.
    let mut zip = ZipWriter::new(writer);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, bytes) in [
        ("mimetype", MIME.as_bytes()),
        ("content.xml", content),
        ("META-INF/manifest.xml", MANIFEST.as_bytes()),
    ] {
        zip.start_file(name, options)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(())
}

pub(super) fn export(
    catalog: &OverrideCatalog,
    limits: &Limits,
    limit: u64,
) -> Result<Vec<u8>, EngineError> {
    let mut workbook = Workbook {
        xml: Writer::new(limit),
    };
    workbook.xml.raw(XML)?;
    workbook.xml.raw(CONTENT)?;
    for (name, layout) in [("paragraph", "para"), ("character", "inline")] {
        let rows: Vec<_> = named_styles(catalog, layout)
            .into_iter()
            .map(Row::Style)
            .collect();
        workbook.sheet(name, &rows)?;
    }
    for (name, category) in [
        ("paragraph_overrides", OverrideCategory::Paragraph),
        ("character_overrides", OverrideCategory::Character),
    ] {
        let rows: Vec<_> = catalog
            .overrides
            .iter()
            .filter(|r| r.category == category)
            .map(Row::Override)
            .collect();
        workbook.sheet(name, &rows)?;
    }
    workbook
        .xml
        .raw("</office:spreadsheet></office:body></office:document-content>")?;
    let content = workbook.xml.finish();
    check_xml(&content, limits, false)?;
    check_xml(MANIFEST.as_bytes(), limits, false)?;
    let mut output = Output::new(limit);
    let result = archive_content(&mut output, &content);
    output.result(result)?;
    Ok(output.finish())
}
