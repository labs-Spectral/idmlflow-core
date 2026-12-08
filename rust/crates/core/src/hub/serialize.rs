//! XML emission shared by the compatibility stages. Charge each encoded byte before appending it.
use super::*;

pub(crate) const DB: &str = "http://docbook.org/ns/docbook";
pub(crate) const CSS: &str = "http://www.w3.org/1996/css";
pub(super) const HUB: &str = "http://transpect.io/hub";
pub(super) const XLINK: &str = "http://www.w3.org/1999/xlink";
pub(crate) const XML: &str = "http://www.w3.org/XML/1998/namespace";

pub(crate) struct Writer {
    bytes: Vec<u8>,
    left: u64,
    pub(super) context_slots: Vec<(usize, HubMetadata)>,
}
impl Writer {
    pub(crate) fn new(limit: u64) -> Self {
        Self {
            bytes: Vec::new(),
            left: limit,
            context_slots: Vec::new(),
        }
    }
    pub(super) fn position(&self) -> usize {
        self.bytes.len()
    }
    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }
    pub(super) fn context(&mut self, slot: HubMetadata) -> Result<()> {
        // Retain native source metadata positions separately from bytes. User-authored XML
        // can carry the same names and values without acquiring a substitution.
        if self.context_slots.len() as u64 >= (self.left + self.bytes.len() as u64) / 32 {
            return Err(EngineError::limit("Hub metadata positions"));
        }
        self.context_slots.push((self.bytes.len(), slot));
        Ok(())
    }
    pub(crate) fn raw(&mut self, s: &str) -> Result<()> {
        self.left = self
            .left
            .checked_sub(s.len() as u64)
            .ok_or_else(|| EngineError::limit("Serialized artifact bytes"))?;
        self.bytes.extend_from_slice(s.as_bytes());
        Ok(())
    }
    fn escape_sequence(ch: char, attribute: bool) -> Option<&'static str> {
        Some(match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' if attribute => "&quot;",
            '\r' => "&#13;",
            '\n' if attribute => "&#10;",
            '\t' if attribute => "&#9;",
            _ => return None,
        })
    }
    /// Byte cost inside a quoted XML attribute, using the writer's exact escapes.
    pub(crate) fn attribute_value_len(s: &str) -> u64 {
        s.chars()
            .map(|ch| Self::escape_sequence(ch, true).map_or(ch.len_utf8(), str::len) as u64)
            .sum()
    }
    fn escape(&mut self, s: &str, attribute: bool) -> Result<()> {
        let mut start = 0;
        for (i, ch) in s.char_indices() {
            let Some(replacement) = Self::escape_sequence(ch, attribute) else {
                continue;
            };
            self.raw(&s[start..i])?;
            self.raw(replacement)?;
            start = i + ch.len_utf8();
        }
        self.raw(&s[start..])
    }
    pub(crate) fn text(&mut self, s: &str) -> Result<()> {
        self.escape(s, false)
    }
    pub(crate) fn attr(&mut self, k: &str, v: &str) -> Result<()> {
        self.raw(" ")?;
        self.raw(k)?;
        self.raw("=\"")?;
        self.escape(v, true)?;
        self.raw("\"")
    }
    pub(crate) fn open(&mut self, name: &str) -> Result<()> {
        self.raw("<")?;
        self.raw(name)
    }
    pub(super) fn start(&mut self, name: &str, attrs: &Attrs) -> Result<()> {
        self.open(name)?;
        for (k, v) in attrs {
            self.attr(k, v)?;
        }
        self.raw(">")
    }
    pub(crate) fn close(&mut self, name: &str) -> Result<()> {
        self.raw("</")?;
        self.raw(name)?;
        self.raw(">")
    }
    pub(super) fn tagged_leaf(
        &mut self,
        node: &XmlNode,
        range: Option<DecodedRange>,
        b: &mut Budget,
    ) -> Result<()> {
        if let (Some(r), XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value }) =
            (range, &node.kind)
        {
            b.charge(value.len())?;
            let offset = |index: u64| {
                value
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(value.len()))
                    .nth(index as usize)
                    .ok_or_else(|| invalid("Invalid tagged note slice"))
            };
            return self.text(&value[offset(r.start.get())?..offset(r.end.get())?]);
        }
        self.leaf(node)
    }
    pub(crate) fn leaf(&mut self, node: &XmlNode) -> Result<()> {
        match &node.kind {
            XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => self.text(value),
            XmlNodeKind::Comment { value } => {
                self.raw("<!--")?;
                self.raw(value)?;
                self.raw("-->")
            }
            XmlNodeKind::ProcessingInstruction { target, data } => {
                self.raw("<?")?;
                self.raw(target)?;
                if let Some(data) = data {
                    self.raw(" ")?;
                    self.raw(data)?;
                }
                self.raw("?>")
            }
            XmlNodeKind::Element { .. } => Err(invalid("Expected an XML leaf")),
        }
    }
}

pub(crate) fn qualified(name: &ExpandedName) -> String {
    name.prefix
        .as_ref()
        .map_or_else(|| name.local.clone(), |p| format!("{p}:{}", name.local))
}
pub(crate) fn declaration(prefix: &str) -> String {
    if prefix.is_empty() {
        "xmlns".into()
    } else {
        format!("xmlns:{prefix}")
    }
}
pub(super) fn attrs(v: &[(&str, &str)]) -> Attrs {
    v.iter()
        .map(|&(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}
pub(super) fn native_start(w: &mut Writer, node: &XmlNode, extra: &Attrs) -> Result<String> {
    let q = qualified(
        node.element_name()
            .ok_or_else(|| invalid("Expected XML element"))?,
    );
    w.open(&q)?;
    for n in &node.namespace_declarations {
        let k = declaration(&n.prefix);
        if !extra.contains_key(&k) {
            w.attr(&k, &n.uri)?;
        }
    }
    for a in node.attributes() {
        if a.name.namespace.is_none() && a.name.local == "MathToolsML" {
            continue;
        }
        let k = qualified(&a.name);
        if !extra.contains_key(&k) {
            w.attr(&k, &a.value)?;
        }
    }
    for (k, v) in extra {
        w.attr(k, v)?;
    }
    w.raw(">")?;
    Ok(q)
}

/// The lexical pass borrows generated UTF-8 bytes. Reserve content before SAX constructs its
/// owned events, including text hidden from text mode and namespace declarations unused by names.
pub(super) fn reserve_generated(
    bytes: &[u8],
    limits: &Limits,
) -> Result<BTreeMap<u64, Vec<String>>> {
    use crate::xml::{XmlBudget, charge};
    use quick_xml::events::Event;
    let mut budget = XmlBudget {
        nodes_left: limits.max_xml_nodes.get(),
        text_left: limits.max_xml_text_bytes.get(),
    };
    let declarations = crate::xml_budget::reserve(bytes, limits, &mut budget)?;
    let mut reader = quick_xml::Reader::from_reader(bytes);
    let mut in_text = false;
    loop {
        let event = reader
            .read_event()
            .map_err(|_| invalid("Invalid generated XML"))?;
        let text = matches!(event, Event::Text(_) | Event::GeneralRef(_));
        let mut size = 0;
        let node = match event {
            Event::Start(tag) | Event::Empty(tag) => {
                for a in tag.attributes() {
                    let a = a.map_err(|_| invalid("Invalid generated attribute"))?;
                    if a.key.as_namespace_binding().is_none() {
                        charge(
                            &mut budget.text_left,
                            decoded_attr_len(&a.value)?,
                            "Generated XML attribute text",
                        )?;
                    }
                }
                true
            }
            Event::Text(v) => {
                size = v.len() as u64;
                !in_text
            }
            Event::GeneralRef(r) => {
                size = entity_len(&r)?;
                !in_text
            }
            Event::CData(v) => {
                size = v.len() as u64;
                true
            }
            Event::Comment(v) => {
                size = v.len() as u64;
                true
            }
            Event::PI(v) => {
                size = v.content().len().saturating_sub(1) as u64;
                true
            }
            Event::Eof => break,
            _ => false,
        };
        if node {
            charge(&mut budget.nodes_left, 1, "Generated XML nodes")?;
        }
        charge(&mut budget.text_left, size, "Generated XML text")?;
        in_text = text;
    }
    Ok(declarations)
}
fn entity_len(raw: &[u8]) -> Result<u64> {
    let name = std::str::from_utf8(raw).map_err(|_| invalid("Invalid entity spelling"))?;
    if quick_xml::escape::resolve_xml_entity(name).is_some() {
        return Ok(1);
    }
    let cp = if let Some(hex) = name.strip_prefix("#x") {
        u32::from_str_radix(hex, 16).ok()
    } else {
        name.strip_prefix('#').and_then(|s| s.parse().ok())
    };
    cp.and_then(char::from_u32)
        .map(|c| c.len_utf8() as u64)
        .ok_or_else(|| invalid("Invalid generated character reference"))
}
fn decoded_attr_len(mut attr: &[u8]) -> Result<u64> {
    let mut len = 0;
    while let Some(at) = attr.iter().position(|&c| c == b'&') {
        len += at as u64;
        attr = &attr[at + 1..];
        let end = attr
            .iter()
            .position(|&c| c == b';')
            .ok_or_else(|| invalid("Unterminated generated character reference"))?;
        len += entity_len(&attr[..end])?;
        attr = &attr[end + 1..];
    }
    Ok(len + attr.len() as u64)
}
pub(super) fn generated_parser(limits: &Limits) -> ::xml::reader::ParserConfig {
    let size = usize::try_from(limits.max_xml_text_bytes.get()).unwrap_or(usize::MAX);
    ::xml::reader::ParserConfig::new()
        .allow_multiple_root_elements(false)
        .ignore_comments(false)
        .max_data_length(size)
        .max_attribute_length(size)
        .max_entity_expansion_depth(0)
        .max_entity_expansion_length(0)
}
pub(crate) fn check_xml(bytes: &[u8], limits: &Limits, unique_ids: bool) -> Result<()> {
    reserve_generated(bytes, limits)?;
    let mut ids = BTreeSet::new();
    for event in generated_parser(limits).create_reader(bytes) {
        if let ::xml::reader::XmlEvent::StartElement { attributes, .. } =
            event.map_err(|e| invalid(&format!("Invalid serialized XML: {e}")))?
            && unique_ids
        {
            for a in attributes {
                if a.name.namespace.as_deref() == Some(XML)
                    && a.name.local_name == "id"
                    && !ids.insert(a.value)
                {
                    return Err(EngineError::new(
                        "duplicate_reference_id",
                        "hub",
                        "Conflicting serialized xml:id",
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod review_limits {
    use super::*;
    fn limits(nodes: u64, text: u64) -> Limits {
        serde_json::from_value(serde_json::json!({"maxPackageBytes":8192,"maxEntries":16,"maxPartBytes":4096,"maxExpandedBytes":8192,"maxXmlDepth":64,"maxXmlNodes":nodes,"maxXmlTextBytes":text,"maxMediaCacheBytes":8192,"maxArtifactBytes":100_000})).unwrap()
    }
    #[test]
    fn review_generated_node_quota() {
        let xml = b"<r><!--a--><?probe x?>t<n/><!--b--></r>";
        assert_eq!(
            check_xml(xml, &limits(5, 500), false).unwrap_err().code(),
            "limit_exceeded"
        );
        check_xml(xml, &limits(6, 500), false).unwrap();
    }
    #[test]
    fn review_generated_data_quota() {
        for xml in [
            "<r>1234567</r>",
            "<r><!--1234567--></r>",
            "<r><?t 1234567?></r>",
            "<r a=\"1234567\"/>",
            "<r><![CDATA[1234567]]></r>",
        ] {
            assert_eq!(
                check_xml(xml.as_bytes(), &limits(500, 6), false)
                    .unwrap_err()
                    .code(),
                "limit_exceeded",
                "{xml}"
            );
            check_xml(xml.as_bytes(), &limits(500, 20), false).unwrap();
        }
    }
}
