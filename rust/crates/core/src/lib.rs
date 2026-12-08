#![forbid(unsafe_code)]
mod artifact_writer;
mod compound;
mod contracts;
mod docbook;
mod editorial;
mod engine;
mod style_exports;
mod style_overrides;
pub use style_overrides::*;
mod error;
mod hub;
pub mod math;
mod names;
mod numbering;
mod options;
mod package;
mod resolve;
mod resources;
mod styles;
mod xml;
mod xml_budget;

pub use contracts::*;
pub use engine::{Engine, RustTransform, TransformContext};
pub use error::*;
pub use package::{
    decode_name as decode_zip_name, path as normalize_package_path, zip_descriptor_length,
};
pub use xml::{ExpandedName, NamespaceDeclaration, XmlArena, XmlAttribute, XmlNode, XmlNodeKind};

pub use resolve::references::validate_references;

pub use hub::tables::{
    CalsColumn, CalsEntry, CalsFileReference, CalsRow, CalsSection, CalsTable, FileRefFragment,
};
pub use resolve::tables::{
    TableCell, TableColumn, TableModel, TableRow, TableSection, TableVariant,
};
