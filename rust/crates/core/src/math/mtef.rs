//! WMF comment extraction and MTEF 3/5 snapshot semantics of mathtype 0.0.7.5.
//! See tests/fixtures/synthetic/math and mtef/LICENSE-mathtype for provenance.
mod templates;

use crate::{EngineError, Limits};

type Result<T> = std::result::Result<T, EngineError>;
fn error(code: &str, message: &str) -> EngineError {
    EngineError::new(code, "math", message)
}
fn truncated() -> EngineError {
    error(
        "truncated_mtef",
        "Incomplete equation comment or MTEF record",
    )
}
fn limit(message: &str) -> EngineError {
    error("limit_exceeded", message)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(len).ok_or_else(truncated)?;
        self.0 = tail;
        Ok(head)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn signed(&mut self) -> Result<i8> {
        Ok(self.byte()? as i8)
    }
    fn word(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn uint(&mut self) -> Result<u16> {
        match self.byte()? {
            255 => self.word(),
            byte => Ok(u16::from(byte)),
        }
    }
    fn count(&mut self) -> Result<u8> {
        u8::try_from(self.signed()?).map_err(|_| error("invalid_mtef", "Negative MTEF count"))
    }
    fn string(&mut self) -> Result<&'a [u8]> {
        let len = self.0.iter().position(|&b| b == 0).ok_or_else(truncated)?;
        let bytes = self.take(len + 1)?;
        Ok(&bytes[..len])
    }
}

fn after_marker<'a>(bytes: &'a [u8], mark: &[u8]) -> Option<Reader<'a>> {
    let pos = bytes.windows(mark.len()).position(|w| w == mark)?;
    Some(Reader(&bytes[pos + mark.len()..]))
}

const MATH_TYPE_MARKER: &[u8] = b"MathTypeUU";
const APPS_MARKER: &[u8] = b"AppsMFCC\x01";

/// Only a WMF META_ESCAPE/MFCOMMENT record establishes the native equation relationship.
/// A complete marker inside a truncated comment still identifies a broken equation.
pub(crate) fn equation_comment(bytes: &[u8]) -> Option<&[u8]> {
    let file = if bytes.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a]) {
        bytes.get(22..)?
    } else {
        bytes
    };
    let header = file.get(..18)?;
    if !matches!(&header[..2], [1, 0] | [2, 0]) || header[2..4] != [9, 0] {
        return None;
    }
    let mut records = &file[18..];
    while let Some(record) = records.get(..6) {
        let words = u32::from_le_bytes(record[..4].try_into().ok()?);
        let len = usize::try_from(words).ok()?.checked_mul(2)?;
        if len < 6 || record[4..6] == [0, 0] {
            return None;
        }
        let payload = &records[..len.min(records.len())];
        if record[4..6] == [0x26, 0x06] && payload.get(6..8) == Some(&[15, 0]) {
            let count = usize::from(u16::from_le_bytes(payload.get(8..10)?.try_into().ok()?));
            let data = payload.get(10..)?;
            let comment = &data[..count.min(data.len())];
            if comment.starts_with(MATH_TYPE_MARKER) || comment.starts_with(APPS_MARKER) {
                return Some(comment);
            }
        }
        records = records.get(len..)?;
    }
    None
}
fn payload(bytes: &[u8]) -> Result<&[u8]> {
    if let Some(mut r) = after_marker(bytes, MATH_TYPE_MARKER) {
        let len = r.take(2)?;
        return r.take(usize::from(u16::from_be_bytes([len[0], len[1]])));
    }
    let mut r = after_marker(bytes, APPS_MARKER)
        .ok_or_else(|| error("missing_mtef", "No MathType equation in WMF"))?;
    // The Ruby parser starts after the first version byte. Its reverse/rotate
    // interprets each of these overlapping four-byte windows as [a,d,c,b].
    let read_length = |r: &mut Reader| -> Result<u32> {
        let b = r.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[3], b[2], b[1]]))
    };
    let total = read_length(&mut r)?;
    if read_length(&mut r)? != total {
        return Err(error("split_mtef", "Equation split over multiple comments"));
    }
    // In a conventional comment the remaining high byte of the data length
    // precedes the application signature. Ruby scans /.+?\x00/ from here.
    let end =
        r.0.windows(2)
            .position(|pair| pair[0] != b'\n' && pair[1] == 0)
            .ok_or_else(truncated)?;
    r.take(end + 2)?;
    r.take(total as usize)
}

// Charge while writing, before appending variable-length data. The stack
// contains only open element names, so nested records never recurse in Rust.
struct Snapshot<'a> {
    limits: &'a Limits,
    xml: String,
    stack: Vec<&'static str>,
    nodes: u64,
    text: u64,
}
impl Snapshot<'_> {
    fn append(&mut self, value: &str) -> Result<()> {
        if self.xml.len() as u64 + value.len() as u64 > self.limits.max_artifact_bytes.get() {
            return Err(limit("MTEF snapshot bytes"));
        }
        self.xml.push_str(value);
        Ok(())
    }
    fn node(&mut self) -> Result<()> {
        if self.nodes == self.limits.max_xml_nodes.get() {
            return Err(limit("MTEF XML nodes"));
        }
        self.nodes += 1;
        Ok(())
    }
    fn open(&mut self, name: &'static str) -> Result<()> {
        if self.stack.len() as u64 >= self.limits.max_xml_depth.get() {
            return Err(limit("MTEF XML depth"));
        }
        self.node()?;
        self.append("<")?;
        self.append(name)?;
        self.append(">")?;
        self.stack.push(name);
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        let name = self.stack.pop().expect("balanced snapshot writer");
        self.append("</")?;
        self.append(name)?;
        self.append(">")
    }
    fn field(&mut self, name: &'static str, value: impl std::fmt::Display) -> Result<()> {
        self.string(name, &value.to_string())
    }
    fn string(&mut self, name: &'static str, value: &str) -> Result<()> {
        self.text_element(name, value.chars())
    }
    fn binary(&mut self, name: &'static str, bytes: &[u8]) -> Result<()> {
        // BinData's BINARY Stringz reaches Nokogiri as one code point per byte,
        // even when two adjacent bytes would also form a valid UTF-8 sequence.
        self.text_element(name, bytes.iter().copied().map(char::from))
    }
    fn text_element(
        &mut self,
        name: &'static str,
        chars: impl Iterator<Item = char>,
    ) -> Result<()> {
        self.open(name)?;
        let mut chars = chars.peekable();
        if chars.peek().is_some() {
            self.node()?;
        }
        for ch in chars {
            self.text += ch.len_utf8() as u64;
            if self.text > self.limits.max_xml_text_bytes.get() {
                return Err(limit("MTEF text bytes"));
            }
            let mut utf8 = [0; 4];
            let escaped: &str = match ch {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '\r' => "&#13;",
                '\t'
                | '\n'
                | ' '..='\u{d7ff}'
                | '\u{e000}'..='\u{fffd}'
                | '\u{10000}'..='\u{10ffff}' => ch.encode_utf8(&mut utf8),
                _ => {
                    return Err(error(
                        "invalid_mtef",
                        "Invalid XML character in MTEF string",
                    ));
                }
            };
            self.append(escaped)?;
        }
        self.close()
    }
}

pub(super) fn check_resource_size(len: usize, limits: &Limits) -> Result<()> {
    if len as u64
        > limits
            .max_part_bytes
            .get()
            .min(limits.max_media_cache_bytes.get())
    {
        return Err(limit("MTEF resource bytes"));
    }
    Ok(())
}

/// Decode the selected embedded WMF bytes to the ordered MTEF XML tree.
/// XML formatting is insignificant. No filename or external resource is opened.
pub fn decode_wmf_mtef(bytes: &[u8], limits: &Limits) -> Result<String> {
    check_resource_size(bytes.len(), limits)?;
    let mut r = Reader(payload(bytes)?);
    let version = r.byte()?;
    if !matches!(version, 3 | 5) {
        return Err(error(
            "unsupported_mtef_version",
            "Only MTEF versions 3 and 5 are supported",
        ));
    }
    let mut out = Snapshot {
        limits,
        xml: String::new(),
        stack: Vec::new(),
        nodes: 0,
        text: 0,
    };
    out.open("root")?;
    out.open("mtef")?;
    out.field("mtef_version", version)?;
    for field in [
        "platform",
        "product",
        "product_version",
        "product_subversion",
    ] {
        out.field(field, r.byte()?)?;
    }
    if version == 5 {
        out.binary("application_key", r.string()?)?;
        out.string(
            "equation_options",
            if r.byte()? == 1 { "inline" } else { "block" },
        )?;
    }
    let mut decoder = Decoder { version, r, out };
    decoder.records()?;
    decoder.out.close()?;
    Ok(decoder.out.xml)
}

struct Decoder<'a, 'b> {
    version: u8,
    r: Reader<'a>,
    out: Snapshot<'b>,
}

const RECORDS: &[&str] = &[
    "end",
    "slot",
    "char",
    "tmpl",
    "pile",
    "matrix",
    "embell",
    "ruler",
    "font_style_def",
    "size",
    "full",
    "sub",
    "sub2",
    "sym",
    "subsym",
    "color",
    "color_def",
    "font_def",
    "eqn_prefs",
    "encoding_def",
];
const HALIGN: &[&str] = &["", "left", "center", "right", "al", "dec"];
const VALIGN: &[&str] = &[
    "top_baseline",
    "center_baseline",
    "bottom_baseline",
    "center",
    "axis",
];
const EMBELL: &[&str] = &[
    "",
    "",
    "emb1DOT",
    "emb2DOT",
    "emb3DOT",
    "emb1PRIME",
    "emb2PRIME",
    "embBPRIME",
    "embTILDE",
    "embHAT",
    "embNOT",
    "embRARROW",
    "embLARROW",
    "embBARROW",
    "embR1ARROW",
    "embL1ARROW",
    "embMBAR",
    "embOBAR",
    "emb3PRIME",
    "embFROWN",
    "embSMILE",
    "embX_BARS",
    "embUP_BAR",
    "embDOWN_BAR",
    "emb4DOT",
    "embU_1DOT",
    "embU_2DOT",
    "embU_3DOT",
    "embU_4DOT",
    "embU_BAR",
    "embU_TILDE",
    "embU_FROWN",
    "embU_SMILE",
    "embU_RARROW",
    "embU_LARROW",
    "embU_BARROW",
    "embU_R1ARROW",
    "embU_L1ARROW",
];
impl Decoder<'_, '_> {
    fn records(&mut self) -> Result<()> {
        loop {
            let tag = self.r.byte()?;
            let id = if self.version == 3 { tag & 15 } else { tag };
            let name = match (self.version, id) {
                (3, 8) => "font",
                (3, 0..=14) | (5, 0..=19) => RECORDS[usize::from(id)],
                (5, 100) => "future",
                (5, 102) => "mt_comment",
                _ => {
                    return Err(error(
                        "unsupported_mtef_record",
                        &format!("Unknown version {} record {id}", self.version),
                    ));
                }
            };
            self.out.open(name)?;
            if id == 0 {
                self.out.close()?; // END is itself a node in the Ruby snapshot.
                self.out.close()?; // Finish its containing record list.
                if self.out.stack.len() == 1 {
                    return Ok(());
                }
            } else if !self.record(id, tag >> 4)? {
                self.out.close()?;
            }
        }
    }

    // True means this record opens a nested record list terminated by END.
    fn record(&mut self, id: u8, tag_options: u8) -> Result<bool> {
        let v3 = self.version == 3;
        let opts = if v3 {
            tag_options
        } else if matches!(id, 1..=6 | 16 | 18) {
            self.r.byte()?
        } else {
            0
        };
        if (v3 && matches!(id, 1..=6 | 8 | 9)) || (!v3 && matches!(id, 1 | 4..=6 | 16 | 18)) {
            self.out.field("options", opts as i8)?;
        }
        let nudge = if matches!(id, 1..=6) && opts & 8 != 0 {
            let x = self.r.signed()?;
            let y = self.r.signed()?;
            Some(if (x, y) == (-128, -128) {
                (i32::from(self.r.word()?), i32::from(self.r.word()?))
            } else {
                (i32::from(x) - 128, i32::from(y) - 128)
            })
        } else {
            None
        };
        if !matches!(id, 3 | 4) {
            self.write_nudge(nudge)?;
        }
        match id {
            1 => {
                if opts & 4 != 0 {
                    self.out.field("line_spacing", self.r.word()?)?;
                }
                if opts & 2 != 0 {
                    self.ruler(true, true)?;
                }
                return Ok(opts & 1 == 0);
            }
            2 => return self.character(opts),
            3 => {
                self.template(nudge)?;
                return Ok(true);
            }
            4 => {
                self.symbol("halign", HALIGN)?;
                self.symbol("valign", VALIGN)?;
                if opts & 2 != 0 {
                    self.ruler(false, false)?;
                }
                return Ok(true);
            }
            5 => {
                self.matrix()?;
                return Ok(true);
            }
            6 => {
                self.symbol("embell", EMBELL)?;
                if v3 {
                    self.r.byte()?;
                }
            }
            7 => self.ruler(true, false)?,
            8 if v3 => {
                let face = self.r.signed()?;
                let style = self.r.signed()?;
                self.out.binary("name", self.r.string()?)?;
                self.out.field("typeface", i16::from(face) + 128)?;
                self.out.field("style", style)?;
            }
            8 => {
                self.out.field("font_def_index", self.r.uint()?)?;
                self.out.field("char_style", self.r.signed()?)?;
            }
            9 => self.size()?,
            10..=14 => (),
            15 => self.out.field("color_def_index", self.r.uint()?)?,
            16 => {
                let (model, components): (_, &[_]) = if opts & 1 == 0 {
                    ("rgb", &["r", "g", "b"])
                } else {
                    ("cmyk", &["c", "m", "y", "k"])
                };
                self.out.open(model)?;
                for &component in components {
                    self.out.field(component, self.r.word()?)?;
                }
                self.out.close()?;
                if opts & 4 != 0 {
                    self.out.binary("color_name", self.r.string()?)?;
                }
            }
            17 => {
                self.out.field("enc_def_index", self.r.uint()?)?;
                self.out.binary("font_name", self.r.string()?)?;
            }
            18 => self.preferences()?,
            19 => self.out.binary("name", self.r.string()?)?,
            100 => {
                let skip = self.r.byte()?;
                self.r.take(usize::from(skip))?;
                self.out.field("skip", skip)?;
            }
            102 => {
                self.out.field("comment_length", self.r.uint()?)?;
                self.out.binary("comment_type", self.r.string()?)?;
                self.out.binary("comment_data", self.r.string()?)?;
            }
            _ => unreachable!("supported records were checked before dispatch"),
        }
        Ok(false)
    }
    fn write_nudge(&mut self, nudge: Option<(i32, i32)>) -> Result<()> {
        if let Some((dx, dy)) = nudge {
            self.out.open("nudge")?;
            self.out.field("dx", dx)?;
            self.out.field("dy", dy)?;
            self.out.close()?;
        }
        Ok(())
    }
    fn symbol(&mut self, field: &'static str, table: &[&str]) -> Result<()> {
        let id = usize::from(self.r.byte()?);
        if let Some(value) = table.get(id).filter(|s| !s.is_empty()) {
            self.out.string(field, value)?;
        }
        Ok(())
    }
    fn ruler(&mut self, expose: bool, nested: bool) -> Result<()> {
        let count = self.r.count()?;
        if nested {
            self.out.open("ruler")?;
        }
        if expose {
            self.out.field("n_stops", count)?;
        }
        for _ in 0..count {
            let kind = self.r.signed()?;
            let value = self.r.word()?;
            if expose {
                self.out.open("tab_stops")?;
                self.out.field("tab_stop_type", kind)?;
                self.out.field("tab_stop", value)?;
                self.out.close()?;
            }
        }
        if nested {
            self.out.close()?;
        }
        Ok(())
    }
    fn character(&mut self, opts: u8) -> Result<bool> {
        let face = i16::from(self.r.signed()?) + 128;
        self.out.field("typeface", face)?;
        let code = if self.version == 3 || opts & 32 == 0 {
            self.r.word()?
        } else {
            0
        };
        self.out.string("mt_code_value", &format!("0x{code:04X}"))?;
        if self.version == 3 {
            return Ok(opts & 2 != 0);
        }
        self.out.field("options", opts as i8)?;
        if opts & 4 != 0 {
            self.out.field("font_position", self.r.byte()?)?;
        } else if opts & 16 != 0 {
            self.out.field("font_position", self.r.word()?)?;
        }
        self.out.string(
            "variation",
            if matches!(face, 1 | 9 | 10) {
                "textmode"
            } else {
                "mathmode"
            },
        )?;
        Ok(opts & 1 != 0)
    }
    fn template(&mut self, nudge: Option<(i32, i32)>) -> Result<()> {
        let id = self.r.byte()?;
        let first = self.r.byte()?;
        let variant = if self.version == 5 && first & 128 != 0 {
            u16::from(first & 127) | (u16::from(self.r.byte()?) << 8)
        } else {
            u16::from(first)
        };
        if self.version == 3 && id > 48 {
            return Err(error(
                "invalid_mtef",
                "Undefined version 3 template variation table",
            ));
        }
        if let Some(selector) = templates::selector(self.version, id, variant) {
            self.out.string("selector", selector)?;
        }
        if self.version == 3 {
            for value in templates::variations3(id, variant) {
                self.out.string("variation", value)?;
            }
        } else {
            for value in templates::variations5(id, variant) {
                self.out.string("variation", value)?;
            }
        }
        self.out
            .field("template_specific_options", self.r.signed()?)?;
        self.write_nudge(nudge)
    }
    fn matrix(&mut self) -> Result<()> {
        self.symbol("valign", VALIGN)?;
        self.symbol("h_just", HALIGN)?;
        self.symbol("v_just", VALIGN)?;
        let rows = self.r.count()?;
        let cols = self.r.count()?;
        self.out.field("rows", rows)?;
        self.out.field("cols", cols)?;
        for (name, count) in [("row_parts", rows), ("col_parts", cols)] {
            let mut packed = 0;
            for index in 0..=count {
                if index % 4 == 0 {
                    packed = self.r.byte()?;
                }
                let pair = if self.version == 3 {
                    3 - index % 4
                } else {
                    index % 4
                };
                self.out.field(name, (packed >> (2 * pair)) & 3)?;
            }
        }
        Ok(())
    }
    fn size(&mut self) -> Result<()> {
        let selector = self.r.signed()?;
        if selector == 101 {
            let point = self.r.word()?;
            if self.version == 5 {
                self.out.field("dsize", 0)?;
            }
            if point != 0 {
                self.out.field("point_size", -i32::from(point))?;
            }
            return Ok(());
        }
        let (logical, delta) = if selector == 100 {
            let logical = self.r.byte()?;
            let raw = self.r.word()?;
            let delta = if self.version == 5 && raw > 255 {
                -i32::from(raw as u8)
            } else {
                i32::from(raw)
            };
            (i16::from(logical), delta)
        } else {
            (i16::from(selector), i32::from(self.r.byte()?) - 128)
        };
        self.out.field("lsize", logical)?;
        self.out.field("dsize", delta.div_euclid(32))
    }
    fn preferences(&mut self) -> Result<()> {
        for (name, count_name) in [("sizes", "sizes_count"), ("spaces", "spaces_count")] {
            let count = self.r.count()?;
            self.out.field(count_name, count)?;
            let mut low = None;
            let mut nibble = || -> Result<u8> {
                if let Some(value) = low.take() {
                    return Ok(value);
                }
                let byte = self.r.byte()?;
                low = Some(byte & 15);
                Ok(byte >> 4)
            };
            for _ in 0..count {
                self.out.open(name)?;
                self.out.field("unit", nibble()?)?;
                loop {
                    let value = nibble()?;
                    self.out.field("nibbles", value)?;
                    if value == 15 {
                        break;
                    }
                }
                self.out.close()?;
            }
        }
        let count = self.r.count()?;
        self.out.field("styles_count", count)?;
        for _ in 0..count {
            self.out.open("styles")?;
            let font = self.r.signed()?;
            self.out.field("font_def", font)?;
            if font != 0 {
                self.out.field("font_style", self.r.signed()?)?;
            }
            self.out.close()?;
        }
        Ok(())
    }
}
