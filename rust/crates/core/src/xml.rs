use crate::{EngineError, Limits, Locator, OffsetUnit, SafeInteger};
use ::xml::{
    common::{Position, TextPosition},
    name::OwnedName,
    reader::{ErrorKind, ParserConfig, XmlEvent},
};
use serde::Serialize;
use std::collections::BTreeSet;

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct ExpandedName {
    pub namespace: Option<String>,
    pub local: String,
    pub prefix: Option<String>,
}
impl From<OwnedName> for ExpandedName {
    fn from(n: OwnedName) -> Self {
        Self {
            namespace: n.namespace,
            local: n.local_name,
            prefix: n.prefix,
        }
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct XmlAttribute {
    pub name: ExpandedName,
    pub value: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum XmlNodeKind {
    Element {
        name: ExpandedName,
        attributes: Vec<XmlAttribute>,
    },
    Text {
        value: String,
    },
    Cdata {
        value: String,
    },
    Comment {
        value: String,
    },
    ProcessingInstruction {
        target: String,
        data: Option<String>,
    },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct NamespaceDeclaration {
    pub prefix: String,
    pub uri: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct XmlNode {
    pub parent: Option<SafeInteger>,
    pub locator: Locator,
    #[serde(
        rename = "namespaceDeclarations",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub namespace_declarations: Vec<NamespaceDeclaration>,
    #[serde(flatten)]
    pub kind: XmlNodeKind,
}
impl XmlNode {
    pub fn attributes(&self) -> &[XmlAttribute] {
        match &self.kind {
            XmlNodeKind::Element { attributes, .. } => attributes,
            _ => &[],
        }
    }
    pub fn attribute(&self, namespace: Option<&str>, local: &str) -> Option<&str> {
        self.attributes()
            .iter()
            .find(|a| a.name.namespace.as_deref() == namespace && a.name.local == local)
            .map(|a| a.value.as_str())
    }
    pub fn source_ref(&self, part: &str) -> crate::SourceRef {
        crate::SourceRef {
            part: part.into(),
            native_id: self.attribute(None, "Self").map(str::to_owned),
            locator: self.locator,
        }
    }
    pub fn element_name(&self) -> Option<&ExpandedName> {
        if let XmlNodeKind::Element { name, .. } = &self.kind {
            Some(name)
        } else {
            None
        }
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
pub struct XmlArena {
    pub nodes: Vec<XmlNode>,
}

pub(crate) struct XmlBudget {
    pub nodes_left: u64,
    pub text_left: u64,
}
pub(crate) fn charge(remaining: &mut u64, quantity: u64, name: &str) -> Result<(), EngineError> {
    *remaining = remaining
        .checked_sub(quantity)
        .ok_or_else(|| EngineError::limit(name))?;
    Ok(())
}
fn location(pos: TextPosition) -> Result<Locator, EngineError> {
    let coordinate = |n: u64| {
        n.checked_add(1)
            .and_then(|n| SafeInteger::try_from(n).ok())
            .ok_or_else(|| EngineError::limit("XML position"))
    };
    Ok(Locator {
        line: coordinate(pos.row())?,
        column: coordinate(pos.column())?,
        unit: OffsetUnit::UnicodeScalar,
    })
}
fn parser_error(error: ::xml::reader::Error) -> EngineError {
    // xml 1.2.1 reports parser quotas as a syntax error without a public subtype.
    const QUOTA: &str =
        "This document is larger/more complex than allowed by the parser's configuration";
    let mut result = match error.kind() {
        ErrorKind::Syntax(message) if message == QUOTA => EngineError::limit("XML parser budget"),
        _ => EngineError::new("invalid_xml", "open", error.to_string()),
    };
    result.set_locator(location(error.position()).ok());
    result
}
impl XmlArena {
    pub(crate) fn parse(
        bytes: &[u8],
        limits: &Limits,
        budget: &mut XmlBudget,
    ) -> Result<Self, EngineError> {
        let size = usize::try_from(budget.text_left).unwrap_or(usize::MAX);
        let mut declarations = crate::xml_budget::reserve(bytes, limits, budget)?;
        let mut element_count = 0;
        let mut parser = ParserConfig::new()
            .allow_multiple_root_elements(false)
            .ignore_comments(false)
            .coalesce_characters(false)
            .ignore_root_level_whitespace(false)
            .max_data_length(size)
            .max_attribute_length(size)
            .max_entity_expansion_depth(0)
            .max_entity_expansion_length(0)
            .create_reader(bytes);
        let mut nodes = Vec::new();
        let mut parents: Vec<SafeInteger> = Vec::new();
        loop {
            let event = parser.next().map_err(parser_error)?;
            let locator = location(parser.position())?;
            let parent = parents.last().copied();
            let mut namespace_declarations = Vec::new();
            let kind = match event {
                XmlEvent::StartDocument { .. } => continue,
                XmlEvent::EndDocument => break,
                XmlEvent::Doctype { .. } => {
                    return Err(EngineError::new(
                        "external_xml_forbidden",
                        "open",
                        "DTD declarations are disabled",
                    ));
                }
                XmlEvent::EndElement { .. } => {
                    parents.pop();
                    continue;
                }
                XmlEvent::StartElement {
                    name,
                    attributes,
                    namespace,
                } => {
                    if parents.len() as u64 >= limits.max_xml_depth.get() {
                        return Err(EngineError::limit("XML depth"));
                    }
                    element_count += 1;
                    for prefix in declarations.remove(&element_count).into_iter().flatten() {
                        // The tokenizer supplies declaration sites. The validating parser supplies
                        // their decoded bindings, including an explicit empty default binding.
                        let uri = namespace.get(&prefix).unwrap_or_default().to_owned();
                        namespace_declarations.push(NamespaceDeclaration { prefix, uri });
                    }
                    let mut names = BTreeSet::new();
                    for a in &attributes {
                        if !names.insert((&a.name.namespace, &a.name.local_name)) {
                            return Err(EngineError::input("Duplicate expanded XML attribute"));
                        }
                        charge(
                            &mut budget.text_left,
                            a.value.len() as u64,
                            "XML attribute text",
                        )?;
                    }
                    parents.push(
                        (nodes.len() as u64)
                            .try_into()
                            .map_err(|_| EngineError::limit("XML nodes"))?,
                    );
                    XmlNodeKind::Element {
                        name: name.into(),
                        attributes: attributes
                            .into_iter()
                            .map(|a| XmlAttribute {
                                name: a.name.into(),
                                value: a.value,
                            })
                            .collect(),
                    }
                }
                XmlEvent::Characters(value) | XmlEvent::Whitespace(value) => {
                    charge(&mut budget.text_left, value.len() as u64, "XML text")?;
                    XmlNodeKind::Text { value }
                }
                XmlEvent::CData(value) => {
                    charge(&mut budget.text_left, value.len() as u64, "XML CDATA")?;
                    XmlNodeKind::Cdata { value }
                }
                XmlEvent::Comment(value) => {
                    charge(&mut budget.text_left, value.len() as u64, "XML comment")?;
                    XmlNodeKind::Comment { value }
                }
                XmlEvent::ProcessingInstruction { name, data } => {
                    charge(
                        &mut budget.text_left,
                        data.as_ref().map_or(0, String::len) as u64,
                        "XML processing instruction",
                    )?;
                    XmlNodeKind::ProcessingInstruction { target: name, data }
                }
            };
            charge(&mut budget.nodes_left, 1, "XML nodes")?;
            nodes.push(XmlNode {
                parent,
                locator,
                namespace_declarations,
                kind,
            });
        }
        Ok(Self { nodes })
    }
}
