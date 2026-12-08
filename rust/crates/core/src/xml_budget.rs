//! Reserve namespace and attribute costs before xml-rs constructs expanded start-tag events.
use crate::{
    EngineError, Limits,
    xml::{XmlBudget, charge},
};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
    name::PrefixDeclaration,
};
use std::{borrow::Cow, collections::BTreeMap};

fn invalid(error: impl std::fmt::Display) -> EngineError {
    EngineError::new("invalid_xml", "open", error.to_string())
}

/// XML delimiters are ASCII bytes in UTF-8, ASCII and Latin-1. For BOM-identified UTF-16,
/// scan decoded characters; the validating parser still reads the unchanged original bytes.
fn lexical_bytes(bytes: &[u8]) -> Result<Cow<'_, [u8]>, EngineError> {
    let (input, read_unit): (&[u8], fn([u8; 2]) -> u16) = match bytes {
        [0xfe, 0xff, rest @ ..] => (rest, u16::from_be_bytes),
        [0xff, 0xfe, rest @ ..] => (rest, u16::from_le_bytes),
        _ => return Ok(Cow::Borrowed(bytes)),
    };
    let units = input.chunks_exact(2);
    if !units.remainder().is_empty() {
        return Err(invalid("Incomplete UTF-16 code unit"));
    }
    let string: String = char::decode_utf16(units.map(|pair| read_unit([pair[0], pair[1]])))
        .collect::<Result<_, _>>()
        .map_err(invalid)?;
    Ok(Cow::Owned(string.into_bytes()))
}

// A spelling is stored once per declaration. Resolving a name reads an integer cost;
// it never allocates a namespace string for that name.
#[derive(Default)]
struct NamespaceCosts {
    current: BTreeMap<Vec<u8>, u64>,
    scopes: Vec<BTreeMap<Vec<u8>, Option<u64>>>,
}
impl NamespaceCosts {
    fn close(&mut self) -> Result<(), EngineError> {
        let changes = self
            .scopes
            .pop()
            .ok_or_else(|| invalid("Unmatched XML end tag"))?;
        for (prefix, previous) in changes {
            if let Some(previous) = previous {
                self.current.insert(prefix, previous);
            } else {
                self.current.remove(&prefix);
            }
        }
        Ok(())
    }

    fn open(
        &mut self,
        tag: &BytesStart<'_>,
        latin1: bool,
        budget: &mut XmlBudget,
        depth_limit: u64,
    ) -> Result<(), EngineError> {
        if self.scopes.len() as u64 >= depth_limit {
            return Err(EngineError::limit("XML depth"));
        }
        let mut changes = BTreeMap::new();
        // Declarations apply to the whole start tag, including attributes before the declaration.
        for attr in tag.attributes().with_checks(false) {
            let attr = attr.map_err(invalid)?;
            charge(&mut budget.nodes_left, 1, "XML attributes")?;
            if let Some(binding) = attr.key.as_namespace_binding() {
                let prefix = match binding {
                    PrefixDeclaration::Default => &[][..],
                    PrefixDeclaration::Named(prefix) => prefix,
                };
                let mut size = attr.value.len() as u64;
                if latin1 {
                    size += attr.value.iter().filter(|b| !b.is_ascii()).count() as u64;
                }
                // Without a DTD, expanding predefined/numeric references can only shrink this upper bound.
                charge(&mut budget.text_left, size, "XML namespace declaration")?;
                if changes.contains_key(prefix) {
                    return Err(invalid("Duplicate XML namespace declaration"));
                }
                let previous = self.current.insert(prefix.to_vec(), size);
                changes.insert(prefix.to_vec(), previous);
            }
        }
        self.scopes.push(changes);
        let element_prefix = tag.name().prefix().map_or(&[][..], |p| p.into_inner());
        self.charge_name(element_prefix, budget)?;
        for attr in tag.attributes().with_checks(false) {
            let attr = attr.map_err(invalid)?;
            if attr.key.as_namespace_binding().is_none()
                && let Some(prefix) = attr.key.prefix()
            {
                self.charge_name(prefix.into_inner(), budget)?;
            }
        }
        Ok(())
    }
    fn charge_name(&self, prefix: &[u8], budget: &mut XmlBudget) -> Result<(), EngineError> {
        let cost = match self.current.get(prefix) {
            Some(&size) => size,
            None if prefix.is_empty() => 0,
            None if prefix == b"xml" => b"http://www.w3.org/XML/1998/namespace".len() as u64,
            None => return Err(invalid("Unbound XML prefix")),
        };
        charge(&mut budget.text_left, cost, "Expanded XML namespace names")
    }
}

pub(crate) fn reserve(
    bytes: &[u8],
    limits: &Limits,
    budget: &mut XmlBudget,
) -> Result<BTreeMap<u64, Vec<String>>, EngineError> {
    let input = lexical_bytes(bytes)?;
    let mut reader = Reader::from_reader(input.as_ref());
    let mut namespaces = NamespaceCosts::default();
    let mut latin1 = false;
    let mut element_count = 0u64;
    let mut declarations = BTreeMap::new();
    loop {
        let event = reader.read_event().map_err(|err| {
            let mut error = invalid(err);
            // quick-xml offsets refer to the scanned byte stream, including after UTF-16 decoding.
            let offset = reader.error_position() as usize;
            let prefix = &input[..offset.min(input.len())];
            let prefix = prefix.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(prefix);
            let mut line = 1u64;
            let mut column = 1u64;
            let mut cr = false;
            for &byte in prefix {
                match byte {
                    b'\r' => {
                        line += 1;
                        column = 1;
                    }
                    b'\n' => {
                        if !cr {
                            line += 1;
                        }
                        column = 1;
                    }
                    _ if latin1 || byte & 0xc0 != 0x80 => column += 1,
                    _ => (),
                }
                cr = byte == b'\r';
            }
            if let (Ok(line), Ok(column)) = (line.try_into(), column.try_into()) {
                error.set_locator(Some(crate::Locator {
                    line,
                    column,
                    unit: crate::OffsetUnit::UnicodeScalar,
                }));
            }
            error
        })?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                element_count += 1;
                namespaces.open(&tag, latin1, budget, limits.max_xml_depth.get())?;
                let local = namespaces.scopes.last().expect("open element");
                if !local.is_empty() {
                    let prefixes = local
                        .keys()
                        .map(|prefix| {
                            if latin1 {
                                Ok(prefix.iter().map(|&byte| char::from(byte)).collect())
                            } else {
                                String::from_utf8(prefix.clone()).map_err(invalid)
                            }
                        })
                        .collect::<Result<_, _>>()?;
                    declarations.insert(element_count, prefixes);
                }
                // The main parser will charge element, content and markup nodes as it emits them.
                if element_count > budget.nodes_left {
                    return Err(EngineError::limit("XML nodes"));
                }
                if empty {
                    namespaces.close()?;
                }
            }
            Event::End(_) => namespaces.close()?,
            Event::Decl(decl) => {
                if let Some(label) = decl.encoding().transpose().map_err(invalid)? {
                    latin1 = std::str::from_utf8(&label)
                        .map_err(invalid)?
                        .parse::<::xml::Encoding>()
                        .map_err(invalid)?
                        == ::xml::Encoding::Latin1;
                }
            }
            Event::DocType(_) => {
                return Err(EngineError::new(
                    "external_xml_forbidden",
                    "open",
                    "DTD declarations are disabled",
                ));
            }
            Event::Eof => return Ok(declarations),
            _ => (),
        }
    }
}
