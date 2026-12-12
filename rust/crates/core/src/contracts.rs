use crate::EngineError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
macro_rules! json_integer {
    ($name:ident, $min:literal) => {
        #[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize)]
        #[cfg_attr(feature = "contract-schema", schemars(extend("minimum" = $min, "maximum" = MAX_SAFE_INTEGER)))]
        #[serde(try_from = "u64", into = "u64")]
        pub struct $name(u64);
        impl TryFrom<u64> for $name {
            type Error = &'static str;
            fn try_from(n: u64) -> Result<Self, Self::Error> {
                if ($min..=MAX_SAFE_INTEGER).contains(&n) {
                    Ok(Self(n))
                } else {
                    Err("integer outside permitted JSON range")
                }
            }
        }
        impl From<$name> for u64 {
            fn from(n: $name) -> u64 {
                n.0
            }
        }
        impl $name {
            pub fn get(self) -> u64 {
                self.0
            }
        }
    };
}
json_integer!(SafeInteger, 0);
json_integer!(PositiveLimit, 1);

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub max_package_bytes: PositiveLimit,
    pub max_entries: PositiveLimit,
    pub max_part_bytes: PositiveLimit,
    pub max_expanded_bytes: PositiveLimit,
    pub max_xml_depth: PositiveLimit,
    pub max_xml_nodes: PositiveLimit,
    pub max_xml_text_bytes: PositiveLimit,
    pub max_media_cache_bytes: PositiveLimit,
    pub max_artifact_bytes: PositiveLimit,
}

impl Limits {
    /// Check the host byte length before copying a package across a runtime boundary.
    pub fn check_package_bytes(&self, length: u64) -> Result<(), EngineError> {
        if length > self.max_package_bytes.get() {
            return Err(EngineError::limit("Package bytes"));
        }
        Ok(())
    }
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Versions {
    pub engine_version: &'static str,
    #[cfg_attr(feature = "contract-schema", schemars(extend("const" = Versions::SCHEMA)))]
    pub schema_version: u32,
    #[cfg_attr(feature = "contract-schema", schemars(extend("const" = Versions::PROTOCOL)))]
    pub protocol_version: u32,
    #[cfg_attr(feature = "contract-schema", schemars(extend("const" = Versions::PROFILE)))]
    pub profile_version: u32,
}
impl Versions {
    pub const SCHEMA: u32 = 1;
    pub const PROTOCOL: u32 = 1;
    pub const PROFILE: u32 = 1;
}
impl Default for Versions {
    fn default() -> Self {
        Self {
            engine_version: env!("CARGO_PKG_VERSION"),
            schema_version: Self::SCHEMA,
            protocol_version: Self::PROTOCOL,
            profile_version: Self::PROFILE,
        }
    }
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationOutput<T> {
    pub value: T,
    pub versions: Versions,
    pub diagnostics: Vec<Diagnostic>,
}
pub type EngineResult<T> = Result<OperationOutput<T>, EngineError>;
impl<T> OperationOutput<T> {
    pub(crate) fn new(value: T) -> Self {
        Self {
            value,
            versions: Versions::default(),
            diagnostics: Vec::new(),
        }
    }
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum OffsetUnit {
    UnicodeScalar,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Locator {
    pub line: SafeInteger,
    pub column: SafeInteger,
    pub unit: OffsetUnit,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceRef {
    pub part: String,
    pub native_id: Option<String>,
    pub locator: Locator,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Diagnostic {
    pub phase: String,
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub part: Option<String>,
    pub locator: Option<Locator>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Handle {
    pub(crate) session: SafeInteger,
    pub(crate) slot: SafeInteger,
}
macro_rules! handles {
    ($($name:ident),+) => { $(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub(crate) Handle);
        #[cfg(feature = "contract-schema")]
        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> { stringify!($name).into() }
            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                let mut schema = generator.subschema_for::<Handle>();
                schema.insert("x-handle".into(), stringify!($name).into());
                schema
            }
        }
    )+ };
}
handles!(
    DocumentId,
    CompoundId,
    SortedId,
    TaggedId,
    HubId,
    EditorialId,
    MappedId,
    PreparationId
);
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "id",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum StageRef {
    Document(DocumentId),
    Compound(CompoundId),
    Sorted(SortedId),
    Tagged(TaggedId),
    Hub(HubId),
    Editorial(EditorialId),
    Mapped(MappedId),
    Preparation(PreparationId),
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceId(pub String);
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceEntry {
    pub resource_id: ResourceId,
    pub relative_path: String,
    pub byte_length: SafeInteger,
    pub sha256: Option<String>,
}
pub type ResourceManifest = Vec<ResourceEntry>;

/// Paths in an assembly manifest are relative to the selected container root.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssemblyManifest {
    pub document_path: String,
    pub entries: ResourceManifest,
}

/// A bare manifest retains the historical document-relative namespace.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OpenResources {
    Manifest(ResourceManifest),
    Assembly(AssemblyManifest),
}

/// Immutable document generation to which a validated host transfer belongs.
/// The transport additionally checks its own job and cancellation generation.
impl DocumentId {
    pub fn resource_generation(self) -> SafeInteger {
        self.0.session
    }
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceNeed {
    pub resource_id: ResourceId,
    pub purpose: ResourcePurpose,
    pub max_bytes: SafeInteger,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResourcePurpose {
    Image,
    Transform,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SuppliedResource {
    pub generation: SafeInteger,
    pub resource_id: ResourceId,
    pub byte_length: SafeInteger,
    /// Owned on entry. Host transfer ownership is resolved by the SDK before this call.
    pub bytes: Vec<u8>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum OperationSpec {
    BuildEditorial {
        profile: EditorialProfile,
    },
    ApplyMapping {
        profile: MappingProfile,
    },
    ApplyMappingWith {
        request: MappingRequest,
    },
    PreparePandoc {
        target: ProjectionTarget,
    },
    ToPandoc {
        supplements: Vec<MathSupplement>,
    },
    ProjectHubProperties {
        options: CompatibilityOptions,
    },
    ProjectHubPropertiesWithFontmaps {
        options: CompatibilityOptions,
        fontmaps: Vec<FontMap>,
    },
    ToHub {
        options: CompatibilityOptions,
    },
    ToDocBook {
        options: DocBookOptions,
    },
    Styles {
        request: StyleExportRequest,
    },
    Artifacts {
        request: ArtifactRequest,
    },
    Modify {
        request: ModifyRequest,
    },
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartMetadata {
    pub byte_length: SafeInteger,
    pub compressed_bytes: SafeInteger,
    pub crc32: u32,
    pub directory: bool,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_path: Option<String>,
    pub source_hash: String,
    pub package_bytes: SafeInteger,
    pub expanded_bytes: SafeInteger,
    pub entry_order: Vec<String>,
    pub parts: BTreeMap<String, PartMetadata>,
    pub limits: Limits,
    pub manifest: ResourceManifest,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub kind: ArtifactKind,
    pub name: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
    pub source: Option<SourceRef>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocBookMediaReference {
    pub image_id: Option<String>,
    pub source: Option<SourceRef>,
    pub original_reference: Option<String>,
    pub origin: Option<MediaOrigin>,
    pub placeholder: Option<MediaPlaceholder>,
    /// Exact returned media artifact with the original encoded bytes, when available.
    pub asset_name: Option<String>,
    pub hub_reference: String,
    pub docbook_reference: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactSet {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub media_references: Vec<DocBookMediaReference>,
    pub artifacts: Vec<Artifact>,
    pub source_hash: String,
    pub effective_options: EffectiveOptions,
    pub diagnostics: Vec<Diagnostic>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArtifactKind {
    CompoundXml,
    SortedXml,
    SortedPreview,
    TaggedXml,
    HubXml,
    HubWithoutSrcpath,
    HubText,
    DocBookXml,
    Statistics,
    Media,
    Css,
    Ods,
    TemplateJson,
    CoverageReport,
    Idml,
    ModifyReport,
    TransformArtifact,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StyleExportKind {
    Css,
    Ods,
    TemplateJson,
    CoverageReport,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StyleExportRequest {
    pub profile_version: u32,
    pub outputs: Vec<StyleExportKind>,
    #[serde(default)]
    pub override_policy: crate::OverridePolicy,
    #[serde(default)]
    pub mapping: Vec<StyleMappingRule>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StyleMappingRule {
    pub selector: String,
    pub operation: StyleOperation,
}

/// Expert audit data, using the vocabulary of the historical mapping inspector.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StyleOperation {
    #[cfg_attr(feature = "contract-schema", schemars(with = "String"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub r#type: Option<String>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "String"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub classes: Option<String>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "SafeInteger"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub level: Option<SafeInteger>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "bool"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub simplify: Option<bool>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "bool"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub empty: Option<bool>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "bool"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub br: Option<bool>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "String"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub wrap: Option<String>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "BTreeMap<String, String>"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_style_attrs"
    )]
    pub attrs: Option<BTreeMap<String, String>>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "bool"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub delete: Option<bool>,
    #[cfg_attr(feature = "contract-schema", schemars(with = "bool"))]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub unwrap: Option<bool>,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

fn present_style_attrs<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, String>>, D::Error> {
    struct UniqueAttrs;
    impl<'de> serde::de::Visitor<'de> for UniqueAttrs {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object with unique attribute names and string values")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut attrs = BTreeMap::new();
            while let Some((key, value)) = map.next_entry()? {
                if attrs.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom(
                        "duplicate style operation attribute",
                    ));
                }
            }
            Ok(attrs)
        }
    }
    deserializer.deserialize_map(UniqueAttrs).map(Some)
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactRequest {
    pub outputs: Vec<ArtifactKind>,
    /// A UTC RFC 3339 instant, applied only to Statistics.
    #[serde(default)]
    pub statistics_instant: Option<String>,
    #[serde(default)]
    pub source_context: SourceContext,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceContext {
    pub basename: Option<String>,
    pub archive_dir_uri: Option<String>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubDocument {
    pub draft: HubDraft,
    pub diagnostics: Vec<Diagnostic>,
    pub source_hash: String,
    /// Fully serialized and bounded before this stage is adopted.
    pub xml: Vec<u8>,
    #[serde(skip)]
    pub(crate) limits: Limits,
    #[serde(skip)]
    pub(crate) draft_diagnostics: usize,
    /// Serialized starts of paragraphs owned by ordered EndnoteRange placements.
    #[serde(skip)]
    pub(crate) endnote_paragraphs: Vec<(usize, SafeInteger)>,
    /// Anonymous Hub imagedata ID -> retained media placement (before any filename rewrite).
    #[serde(skip)]
    pub(crate) media_ids: BTreeMap<String, usize>,
    #[serde(skip)]
    pub(crate) bare_endnotes: Vec<(usize, usize, SafeInteger)>,
    #[serde(skip)]
    pub(crate) context_slots: Vec<(usize, HubMetadata)>,
}
#[derive(Debug, Copy, Clone)]
pub(crate) enum HubMetadata {
    BasenameKeyword,
    ArchiveKeyword,
    ImageBasename,
    EmbeddedAltDirectory,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveOptions {
    pub entrypoint: String,
    pub values: BTreeMap<String, serde_json::Value>,
}

/// DocBook conversion settings with defaults independent of host environment variables.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct DocBookOptions {
    pub typography: bool,
    pub thin_spaces: bool,
    pub linebreaks: bool,
    pub ignore_overrides: bool,
    pub media: String,
    pub raster: Option<String>,
    pub vector: Option<String>,
}

impl Default for DocBookOptions {
    fn default() -> Self {
        Self {
            typography: false,
            thin_spaces: false,
            linebreaks: false,
            ignore_overrides: false,
            media: "Links".into(),
            raster: None,
            vector: None,
        }
    }
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct CompatibilityOptions {
    pub entrypoint: String,
    pub overrides: BTreeMap<String, serde_json::Value>,
}
impl Default for CompatibilityOptions {
    fn default() -> Self {
        Self {
            entrypoint: "P002".into(),
            overrides: BTreeMap::new(),
        }
    }
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct InspectOptions {
    pub compatibility: CompatibilityOptions,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StyleCategory {
    Paragraph,
    Character,
    Object,
    Table,
    Cell,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StyleKey {
    pub category: StyleCategory,
    pub native_id: String,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BasedOn {
    pub reference: String,
    pub value_type: Option<String>,
    pub source: SourceRef,
    pub resolved: Option<StyleKey>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleProperty {
    pub name: crate::ExpandedName,
    pub source: SourceRef,
    pub representation: StylePropertyRepresentation,
    pub value: String,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StylePropertyRepresentation {
    Attribute,
    Element,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleDescription {
    pub key: StyleKey,
    pub source: SourceRef,
    pub name: String,
    pub group_path: Vec<String>,
    pub normalized_name: String,
    pub normalized_group_path: Vec<String>,
    /// Candidate Hub name. Colliding candidates stay visible in the catalog.
    pub hub_slug: String,
    pub based_on: Option<BasedOn>,
    pub native_properties: Vec<StyleProperty>,
    pub effective_properties: Vec<StyleProperty>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleUsage {
    pub source: SourceRef,
    pub category: StyleCategory,
    pub property: String,
    pub reference: String,
    pub style: Option<StyleKey>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceLink {
    pub source: SourceRef,
    pub property: String,
    pub reference: String,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub source_hash: String,
    pub options: InspectOptions,
    pub effective_options: EffectiveOptions,
    pub source_ids: Vec<SourceRef>,
    pub styles: Vec<StyleDescription>,
    pub style_usages: Vec<StyleUsage>,
    pub links: Vec<SourceLink>,
}

/// An assembled source view. The XML and native references remain in the document's source arenas.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompoundDocument {
    pub source_hash: String,
    pub options: CompatibilityOptions,
    pub effective_options: EffectiveOptions,
    pub parts: Vec<String>,
    pub nodes: Vec<CompoundNode>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompoundNode {
    /// Index into `CompoundDocument::parts`.
    pub part: SafeInteger,
    /// Index in that part's immutable XML arena.
    pub source_node: SafeInteger,
    /// Parent in the compound, which can belong to a different part.
    pub parent: Option<SafeInteger>,
    pub xml_base: Option<String>,
    pub source_path: Option<String>,
    pub included_from: Option<SourceRef>,
}

/// Source node indexes address the immutable parent compound. Ordered-node parents
/// address the placement list instead, so that moved anchors retain their original identity.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSource {
    pub source_hash: String,
    pub options: CompatibilityOptions,
    pub effective_options: EffectiveOptions,
    pub effects: ResolutionEffects,
    pub story_order: Vec<String>,
    pub ordered_nodes: Vec<ResolvedNode>,
    pub frames: Vec<ResolvedFrame>,
    pub paragraphs: Vec<ResolvedParagraph>,
    /// All placed fields in post-Document order, independent of Hub conversion options.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub math_tools_fields: Vec<ResolvedMathToolsField>,
    pub xml_tags: Vec<SourceXmlTag>,
    pub has_nested_instructions: bool,
    pub relations: Vec<SourceRelation>,
    pub reference_graph: ReferenceGraph,
    pub tables: Vec<crate::TableModel>,
    pub backing_stories: Vec<SafeInteger>,
    pub workspace: WorkspaceBoundary,
    #[serde(skip)]
    pub(crate) diagnostics: Vec<Diagnostic>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolutionEffects {
    pub workspace_tolerance_pt: f64,
    pub include_off_workspace: bool,
    pub fixed_layout: bool,
    pub discard_tagging: bool,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedNode {
    pub node: SafeInteger,
    pub parent: Option<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedFrame {
    pub node: SafeInteger,
    pub story: Option<SafeInteger>,
    pub previous: Option<SafeInteger>,
    pub next: Option<SafeInteger>,
    pub layer: Option<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RelationKind {
    StoryId,
    StoryRef,
    FigureRef,
    Footnote,
    Endnote,
    EndnoteRange,
    PaginationNote,
    PaginationCondition,
    RevisionNote,
    PageReference,
    XmlContent,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRelation {
    pub kind: RelationKind,
    pub source: SafeInteger,
    pub target: Option<SafeInteger>,
    pub value: Option<String>,
    pub number: Option<i64>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceBoundary {
    pub compound: CompoundId,
    pub generation: SafeInteger,
    pub objects: Vec<WorkspaceObject>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceObject {
    pub node: SafeInteger,
    pub source: SourceRef,
    pub kind: String,
    pub native_on_workspace: bool,
    pub decision: Option<bool>,
    pub reason: WorkspaceReason,
    pub on_workspace: bool,
    pub layout: Option<FixedLayout>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceReason {
    Inside,
    Outside,
    NoSpread,
    IncompletePath,
    NonstandardSpread,
    UnsupportedShape,
    GroupChildren,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixedLayout {
    pub id: String,
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub rotation_degrees: Option<f64>,
    pub page: Option<SafeInteger>,
    pub z_index: Option<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspacePolicy {
    pub compound: CompoundId,
    pub generation: SafeInteger,
    pub decisions: Vec<WorkspaceDecision>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceDecision {
    pub source: SourceRef,
    pub on_workspace: bool,
}

/// Placements index ordered_nodes. Source indexes refer to the immutable compound.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedParagraph {
    pub scope: SafeInteger,
    pub paragraph_range: SafeInteger,
    pub placement: SafeInteger,
    /// First constituent with the group's single named paragraph style, in the placement arena.
    pub style_placement: Option<SafeInteger>,
    pub style: Option<StyleKey>,
    pub constituents: Vec<ParagraphConstituent>,
    pub distinct_styles: SafeInteger,
    pub runs: Vec<ResolvedRun>,
    /// Break-bounded field membership and its enclosing style ranges, independent of text runs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub math_tools_ranges: Vec<ParagraphMathToolsRange>,
    pub end_break: Option<ParagraphBreak>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedMathToolsField {
    pub kind: MathSourceKind,
    pub owner_placement: SafeInteger,
    pub field_placement: SafeInteger,
    /// Paragraph traversal slot. An attribute opens its owner's content after Properties,
    /// a direct field uses its physical position, and a property closes its owner's content.
    /// A closing slot can equal ordered_nodes.len().
    pub insertion_boundary: SafeInteger,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphMathToolsRange {
    /// Index into ResolvedSource.math_tools_fields.
    pub field: SafeInteger,
    pub character_placement: Option<SafeInteger>,
    pub paragraph_placement: SafeInteger,
}
/// Membership in one break-bounded paragraph, in placement order.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphConstituent {
    pub placement: SafeInteger,
    pub source_node: SafeInteger,
    pub style: Option<StyleKey>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphBreak {
    pub placement: SafeInteger,
    /// For U+2029 in decoded Content. A native Br has no text offset.
    pub range: Option<DecodedRange>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunKind {
    Text,
    VariableResult,
    Tab,
    EndNestedStyle,
    FootnoteMarker,
    IndentToHere,
    RightTab,
    PageNumber,
    ProcessingInstruction,
    Object,
}
/// Half-open Unicode scalar offsets in one decoded XML text node or ResultText attribute.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedRange {
    pub start: SafeInteger,
    pub end: SafeInteger,
    pub unit: OffsetUnit,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRun {
    pub kind: RunKind,
    pub text: String,
    pub source_node: SafeInteger,
    pub placement: SafeInteger,
    /// Occurrence of the native paragraph range in the ordered placement arena.
    pub paragraph_placement: SafeInteger,
    pub paragraph_range: SafeInteger,
    pub character_range: Option<SafeInteger>,
    pub character_style: Option<StyleKey>,
    pub range: Option<DecodedRange>,
    pub nested: Option<NestedApplication>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NestedApplication {
    pub style: StyleKey,
    pub instruction_node: SafeInteger,
    pub drop_cap_lines: Option<SafeInteger>,
}
/// Native tag and XMLAttribute compound indexes, including unplaced and backing-story tags.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceXmlTag {
    pub source_node: SafeInteger,
    pub attributes: Vec<SafeInteger>,
    pub backing: bool,
    pub sole_cell_child: bool,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaggedDocument {
    pub sorted: SortedId,
    pub options: CompatibilityOptions,
    pub effective_options: EffectiveOptions,
    pub srcpaths: bool,
    pub discard_tagging: bool,
    pub fixed_layout: bool,
    pub nodes: Vec<TaggedNode>,
    /// Actual insertions after tagged cleanup, including repeated placements.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub math_tools_fields: Vec<TaggedMathToolsField>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaggedMathToolsField {
    pub field: SafeInteger,
    pub attachment: TaggedAttachment,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaggedNode {
    /// Temporary source field carried through compatibility regrouping, then extracted into attachments.
    #[serde(skip)]
    pub(crate) math_tools_field: Option<SafeInteger>,
    /// Decoded scalar range when unstyled native note text has no paragraph run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_text_range: Option<DecodedRange>,
    /// Exact ordered EndnoteRange owning a generated block or bare content slice.
    #[serde(skip)]
    pub(crate) endnote_owner: Option<SafeInteger>,
    pub parent: Option<SafeInteger>,
    pub placement: Option<SafeInteger>,
    pub source_node: Option<SafeInteger>,
    pub origin: TagOrigin,
    pub name: Option<crate::ExpandedName>,
    /// Keys use Clark notation for namespaced attributes and local names otherwise.
    pub attributes: BTreeMap<String, String>,
    pub namespaces: BTreeMap<String, String>,
    pub source_path: Option<String>,
    /// Indexes into the parent resolved source; multiple fragments can share one original range.
    pub run: Option<TaggedRunRef>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TagOrigin {
    Generated,
    Embedded,
    Native,
    Run,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaggedRunRef {
    pub paragraph: SafeInteger,
    pub run: SafeInteger,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubDraft {
    pub equations: Vec<HubEquation>,
    /// Tagged nodes omitted by the MathTools preparation step.
    pub math_omissions: Vec<SafeInteger>,
    pub media: HubMedia,
    pub tables: Vec<crate::CalsTable>,
    pub tagged: TaggedId,
    pub versions: Versions,
    pub effective_options: EffectiveOptions,
    pub references: HubReferences,
    pub inventory: PropertyInventory,
    pub catalog: Vec<HubRule>,
    pub nodes: Vec<HubPropertyNode>,
    pub language: Option<String>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize, Default, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub struct PropertyInventory {
    pub mapped: u32,
    pub declared_unsupported: u32,
    pub ignored: u32,
    pub value_rules: u32,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubRule {
    pub key: Option<StyleKey>,
    pub native_name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group_path: Vec<String>,
    pub name: String,
    pub layout_type: String,
    pub source_node: Option<SafeInteger>,
    pub properties: HubProperties,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubPropertyNode {
    pub tagged_node: SafeInteger,
    pub properties: HubProperties,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HubProperties {
    pub attributes: BTreeMap<String, String>,
    pub wrappers: Vec<String>,
    pub linked_styles: Vec<String>,
    pub tabs: Vec<BTreeMap<String, String>>,
    pub outcomes: Vec<PropertyOutcome>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum PropertyOutcome {
    Mapped(PropertyTrace),
    DeclaredUnsupported(PropertyTrace),
    Ignored(PropertyTrace),
    Unlisted {
        name: String,
        #[serde(rename = "sourceNode")]
        source_node: Option<SafeInteger>,
    },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertyTrace {
    pub rule_id: &'static str,
    pub line: u32,
    /// Compound index of the physical property or its owning attribute element.
    pub source_node: Option<SafeInteger>,
    pub matched_lines: Vec<u32>,
}

/// Source-node keys address the immutable compound. An identity addresses a particular
/// occurrence of a physical XML node and survives session and stage-handle changes.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceGraph {
    pub nodes: BTreeMap<SafeInteger, ReferenceNode>,
    pub edges: Vec<ReferenceEdge>,
    pub notes: Vec<NativeNote>,
    pub topics: Vec<IndexTopic>,
    pub restart_endnotes: bool,
    pub index_labels: BTreeMap<SafeInteger, String>,
    pub page_markers: Vec<IndexPageMarker>,
    /// Resolved cross-reference and destination topic for each See edge in a directed cycle.
    #[serde(skip)]
    pub(crate) cyclic_see_links: Vec<(SafeInteger, SafeInteger)>,
    #[serde(skip)]
    pub(crate) diagnostics: Vec<Diagnostic>,
}
impl ReferenceGraph {
    pub fn unresolved(&self) -> Vec<&ReferenceEdge> {
        self.edges
            .iter()
            .filter(|edge| crate::resolve::references::edge_problem(self, edge).is_some())
            .collect()
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceNode {
    pub source: SourceRef,
    pub identity: String,
    pub kind: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReferenceUse {
    Hyperlink,
    PageItem,
    PageDestination,
    FootnoteCall,
    EndnoteCall,
    EndnoteBacklink,
    IndexPlacement,
    IndexSourcePage,
    See,
    SeeAlso,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceEdge {
    pub source: SafeInteger,
    /// Defining Hyperlink, owning EndnoteRange or Topic, as applicable.
    pub owner: Option<SafeInteger>,
    pub usage: ReferenceUse,
    pub target: ReferenceTarget,
    pub per_story_number: Option<i64>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ReferenceTarget {
    Internal {
        node: SafeInteger,
    },
    External {
        href: String,
        destination: Option<SafeInteger>,
    },
    Unresolved {
        reason: &'static str,
    },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeNote {
    pub node: SafeInteger,
    pub kind: NoteKind,
    pub blocks: Vec<NoteBlock>,
    pub author: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteKind {
    Footnote,
    Endnote,
    Revision,
    Pagination,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteBlock {
    /// Physical text / inline object sources. Text ranges count decoded Unicode scalars.
    pub content: Vec<NoteContent>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteContent {
    pub node: SafeInteger,
    pub range: Option<DecodedRange>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexTopic {
    pub node: SafeInteger,
    pub parent: Option<SafeInteger>,
    pub name: String,
    pub sort_as: Option<String>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubReferences {
    /// Tagged superscript wrappers remapped to phrase because their only meaningful children are footnotes.
    pub note_only_superscripts: Vec<SafeInteger>,
    pub elements: Vec<HubReference>,
    pub index_terms: Vec<HubIndexTerm>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubReference {
    /// Physical use, which can wrap an object at a different source node.
    pub use_source: SafeInteger,
    pub attachment: Option<TaggedAttachment>,
    /// Runs covered by this particular link occurrence, including ranges split across paragraphs.
    pub content_runs: Vec<TaggedRunRef>,
    pub source_node: SafeInteger,
    pub placement: SafeInteger,
    pub name: &'static str,
    pub id: Option<String>,
    pub linkend: Option<String>,
    pub href: Option<String>,
    pub role: Option<&'static str>,
    pub remap: Option<&'static str>,
    pub number: Option<i64>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubIndexTerm {
    pub source_node: SafeInteger,
    pub placement: Option<SafeInteger>,
    pub id: String,
    pub levels: Vec<SafeInteger>,
    pub source_page: Option<SafeInteger>,
    pub page_number: Option<String>,
    pub page_number_source: Option<SafeInteger>,
    pub page_number_role: Option<&'static str>,
    pub cross_references: Vec<HubIndexCrossReference>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubIndexCrossReference {
    pub text: String,
    pub source_node: SafeInteger,
    pub usage: ReferenceUse,
    pub target_topic: Option<SafeInteger>,
    pub linkend: Option<String>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexPageMarker {
    /// HiddenText or URL destination (or its referring Hyperlink).
    pub owner: SafeInteger,
    pub source: SafeInteger,
    pub end: bool,
    pub number: String,
    pub hidden_text: Option<String>,
}

/// A reference is inserted immediately before this tagged child; None denotes
/// the end of the receiver. Both coordinates index TaggedDocument.nodes.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaggedAttachment {
    pub parent: SafeInteger,
    pub before: Option<SafeInteger>,
}

/// A compatibility reference can change without changing the original file bytes.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPlacement {
    pub source: SourceRef,
    pub source_node: SafeInteger,
    pub tagged_node: SafeInteger,
    pub graphic_kind: String,
    pub graphic_node: SafeInteger,
    pub caption: Option<String>,
    pub original_reference: Option<String>,
    pub fileref: String,
    pub alt: Option<String>,
    pub artifact: bool,
    pub embedded: bool,
    pub dimensions: MediaDimensions,
    pub variants: Vec<MediaVariant>,
    pub resource: MediaResource,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaDimensions {
    pub shape_points: Option<[f64; 2]>,
    pub image_pixels: Option<[f64; 2]>,
    pub actual_ppi: Option<String>,
    pub effective_ppi: Option<String>,
    pub fixed_layout: bool,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaVariant {
    pub condition: String,
    pub fileref: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaResource {
    pub origin: Option<MediaOrigin>,
    pub matched_by: Option<MediaMatch>,
    pub asset: Option<SafeInteger>,
    pub placeholder: Option<MediaPlaceholder>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
pub enum MediaOrigin {
    Manifest(ResourceId),
    Package(String),
    Embedded(SafeInteger),
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaMatch {
    Path,
    RelativeToPart,
    UniqueBasename,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaPlaceholder {
    Missing,
    Ambiguous,
    NonEmbeddable,
    InvalidData,
    Budget,
    ExtractionDisabled,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubMedia {
    pub placements: Vec<MediaPlacement>,
    /// Copied bytes retain their source encoding. A byte copy does not imply a codec.
    pub assets: Vec<Artifact>,
    pub embedded: Vec<EmbeddedMedia>,
    pub table_alternatives: Vec<TableMediaAlternative>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedMedia {
    pub source: SourceRef,
    pub content_type: String,
    pub fileref: String,
    pub base64: String,
    pub asset: Option<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableMediaAlternative {
    pub tagged_table: SafeInteger,
    pub alternative: SafeInteger,
    pub resource: MediaResource,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum EquationContent {
    EmbeddedWmf(Vec<u8>),
    MathTools(String),
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EquationInput {
    pub source: SourceRef,
    pub content: EquationContent,
    pub limits: Limits,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FontMap {
    pub uri: String,
    pub xml: String,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MathSpaceHandling {
    #[default]
    Mspace,
    Char,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MathDisplay {
    Inline,
    Block,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MathStage {
    MtefXml,
    ColorRange,
    Xml2mml,
    MapFonts,
    HandleWhitespace,
    OperatorElements,
    CombineElements,
    SplitElements,
    RepairSubsup,
    CleanUp,
}
impl MathStage {
    pub const ALL: [Self; 10] = [
        Self::MtefXml,
        Self::ColorRange,
        Self::Xml2mml,
        Self::MapFonts,
        Self::HandleWhitespace,
        Self::OperatorElements,
        Self::CombineElements,
        Self::SplitElements,
        Self::RepairSubsup,
        Self::CleanUp,
    ];
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct MathOptions {
    pub mml_space_handling: MathSpaceHandling,
    pub em_width: String,
    pub en_width: String,
    pub standard_width: String,
    pub thin_width: String,
    pub hair_width: String,
    pub zero_width: String,
    pub snapshots: Vec<MathStage>,
    pub debug: bool,
}
impl Default for MathOptions {
    fn default() -> Self {
        Self {
            mml_space_handling: Default::default(),
            em_width: "1em".into(),
            en_width: "0.33em".into(),
            standard_width: "0.16em".into(),
            thin_width: "0.08em".into(),
            hair_width: "0.08em".into(),
            zero_width: "0em".into(),
            snapshots: vec![],
            debug: false,
        }
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MathSnapshot {
    pub stage: MathStage,
    pub xml: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MathMlResult {
    pub source: SourceRef,
    pub display: MathDisplay,
    pub mathml: String,
    pub snapshots: Vec<MathSnapshot>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MathSourceKind {
    EmbeddedWmf,
    MathToolsAttribute,
    MathToolsProperty,
    MathToolsElement,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubMathField {
    /// Index into ResolvedSource.math_tools_fields for this particular ordered occurrence.
    #[serde(skip)]
    pub resolved_field: SafeInteger,
    /// Physical source occurrence. For an attribute this identifies its owning element.
    pub source_node: SafeInteger,
    pub source: SourceRef,
    /// Insert before this immediate tagged child, or append to the tagged parent.
    pub attachment: TaggedAttachment,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubEquation {
    pub tagged_node: SafeInteger,
    pub source_node: SafeInteger,
    pub source_kind: MathSourceKind,
    pub field: Option<HubMathField>,
    pub media_placement: Option<SafeInteger>,
    pub result: MathMlResult,
}

/// These effective v1 text choices are independent of native character substitution.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialTextDefaults {
    pub typography: bool,
    pub thin_spaces: bool,
    pub normalize_office_typography_ast: bool,
    pub preserve_logical_breaks: bool,
}
/// Editorial profile v1 keeps the P001 workspace, tagging and embedded resource baseline.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct EditorialProfile {
    pub profile_version: u32,
    pub include_mixed_layer_stories: bool,
    pub include_off_workspace: bool,
    pub keep_source_tagging: bool,
}
impl Default for EditorialProfile {
    fn default() -> Self {
        Self {
            profile_version: 1,
            include_mixed_layer_stories: false,
            include_off_workspace: false,
            keep_source_tagging: false,
        }
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QualifiedStyle {
    pub category: StyleCategory,
    #[serde(default)]
    pub group_path: Vec<String>,
    pub name: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdmlSpacePolicy {
    #[default]
    IndesignThinToNnbspV1,
    Preserve,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SoftHyphenPolicy {
    #[default]
    Preserve,
    Remove,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields, rename_all_fields = "camelCase")]
pub enum MappingTarget {
    Neutral,
    Delete,
    Plain,
    Para,
    Header {
        level: u8,
    },
    BlockQuote,
    NativeList,
    OrderedList,
    BulletList,
    DefinitionList {
        term_role: String,
        definition_role: String,
    },
    LineBlock,
    CodeBlock,
    HorizontalRule,
    Div,
    Table,
    Figure,
    RawBlock {
        format: String,
        adapter_version: String,
    },
    Str,
    Space,
    SoftBreak,
    LineBreak,
    Emph,
    Strong,
    Underline,
    Strikeout,
    Superscript,
    Subscript,
    SmallCaps,
    Quoted {
        quote_type: QuoteType,
    },
    Code,
    Math,
    Link,
    Image,
    Note,
    Cite {
        citation_attribute: String,
    },
    Span,
    RawInline {
        format: String,
        adapter_version: String,
    },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuoteType {
    SingleQuote,
    DoubleQuote,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GeneratedNumberPolicy {
    #[default]
    Preserve,
    /// Permit an accurately calculated composite label in a paragraph when list attributes cannot express it.
    Materialize,
    Omit,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MappingRule {
    pub source: QualifiedStyle,
    pub target: MappingTarget,
    /// Reusable policy for this named paragraph style. Actual losses belong to the receipt.
    #[serde(default)]
    pub generated_number_policy: GeneratedNumberPolicy,
    #[serde(default)]
    pub roles: Vec<String>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct MappingProfile {
    pub profile_version: u32,
    pub name: String,
    pub roles: Vec<String>,
    pub rules: Vec<MappingRule>,
    pub idml_space_policy: IdmlSpacePolicy,
    pub soft_hyphen_policy: SoftHyphenPolicy,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReferencePolicy {
    KeepText,
    Strict,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MappingRequest {
    pub profile: MappingProfile,
    pub references: ReferencePolicy,
}
impl Default for MappingProfile {
    fn default() -> Self {
        Self {
            profile_version: 1,
            name: "Editorial".into(),
            roles: vec![],
            rules: vec![],
            idml_space_policy: IdmlSpacePolicy::default(),
            soft_hyphen_policy: SoftHyphenPolicy::default(),
        }
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialEvent {
    pub reason: &'static str,
    pub source: SourceRef,
    pub placement: Option<SafeInteger>,
    pub text_scalars: SafeInteger,
    pub resources: SafeInteger,
    /// Individual edited Unicode scalar offsets in the decoded source node or attribute.
    pub offsets: Vec<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialRun {
    pub source: SourceRef,
    pub placement: SafeInteger,
    pub source_node: SafeInteger,
    pub kind: RunKind,
    pub text: String,
    pub range: Option<DecodedRange>,
    /// Explicit, nested and native drop-cap named styles in application order.
    pub styles: Vec<StyleKey>,
    /// Index into its native resolved paragraph's runs, including native nested provenance.
    pub resolved_run: Option<SafeInteger>,
    pub technical_text: bool,
    /// Source Unicode scalar offsets skipped by selection inside this run.
    pub removed_feff: Vec<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialParagraph {
    pub resolved_paragraph: Option<SafeInteger>,
    pub source: SourceRef,
    pub placement: SafeInteger,
    /// Native paragraph-range placements contributing to this logical paragraph.
    pub constituents: Vec<SafeInteger>,
    /// Physical caption in the compound, including an unwrapped XMLTag/caption.
    pub caption_node: Option<SafeInteger>,
    pub style: Option<StyleKey>,
    pub runs: Vec<EditorialRun>,
    pub end_break: bool,
    pub source_break: Option<ParagraphBreak>,
    pub math_fields: Vec<SafeInteger>,
    pub list_properties: BTreeMap<String, String>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialDocument {
    pub text_defaults: EditorialTextDefaults,
    pub profile: EditorialProfile,
    pub resolved: ResolvedSource,
    pub styles: Vec<StyleDescription>,
    pub used_styles: Vec<StyleKey>,
    /// Native numbered occurrences removed during selection can make a later continuation uncertain.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded_numbering: Vec<ExcludedNumbering>,
    pub media: Vec<EditorialMedia>,
    pub paragraphs: Vec<EditorialParagraph>,
    /// Ordered placements retained by this selection, including non-text relationships/resources.
    pub selected_placements: Vec<SafeInteger>,
    pub events: Vec<EditorialEvent>,
    pub diagnostics: Vec<Diagnostic>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedParagraph {
    pub paragraph: SafeInteger,
    pub math_fields: Vec<SafeInteger>,
    /// Index in MappingProfile.rules. Absent for preassociated system defaults.
    pub rule: Option<SafeInteger>,
    pub runs: Vec<MappedRun>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedRun {
    pub run: SafeInteger,
    pub rules: Vec<SafeInteger>,
    pub text: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedDocument {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_policy: Option<ReferencePolicy>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mapping_deleted_targets: Vec<SafeInteger>,
    /// Explicit character rule for each retained native mathematical field occurrence.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub math_field_rules: BTreeMap<SafeInteger, SafeInteger>,
    pub editorial: EditorialId,
    pub profile: MappingProfile,
    pub paragraphs: Vec<MappedParagraph>,
    pub selected_placements: Vec<SafeInteger>,
    pub events: Vec<EditorialEvent>,
}

/// Native media identity before format qualification, cache transfer or writer embedding.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialMedia {
    pub placement: SafeInteger,
    pub shape_node: SafeInteger,
    pub graphic_node: SafeInteger,
    pub caption_node: Option<SafeInteger>,
    pub original_reference: Option<String>,
    pub origin: Option<MediaOrigin>,
    pub matched_by: Option<MediaMatch>,
    pub unavailable: Option<MediaPlaceholder>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcludedNumbering {
    pub resolved_paragraph: SafeInteger,
    pub container: ListContainer,
    pub family: Option<String>,
    pub level: Option<u8>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberingScope {
    pub across_stories: Option<bool>,
    pub across_documents: Option<bool>,
}
/// An index into this generation’s editorial paragraphs. Any retained numbered constituent
/// identifies its one logical generated number.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OmitGeneratedNumber {
    pub editorial: EditorialId,
    pub paragraph: SafeInteger,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListContainer {
    pub placement: SafeInteger,
    pub caption_node: Option<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum NumberStyle {
    Decimal,
    UpperAlpha,
    LowerAlpha,
    UpperRoman,
    LowerRoman,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum NumberDelimiter {
    Period,
    OneParen,
    TwoParens,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct OrderedListAttributes {
    pub start: SafeInteger,
    pub style: NumberStyle,
    pub delimiter: NumberDelimiter,
}
/// Paragraph references index MappedDocument.paragraphs, lists index ListAnalysis.lists.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ListBlock {
    Paragraph(SafeInteger),
    List(SafeInteger),
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticList {
    pub container: ListContainer,
    pub level: u8,
    pub family: Option<String>,
    pub parent: Option<SafeInteger>,
    pub attributes: Option<OrderedListAttributes>,
    pub items: Vec<Vec<ListBlock>>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OmissionScope {
    Occurrence,
    ReusableRule,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MarkerDisposition {
    Native,
    Materialized {
        label: String,
        rule: Option<SafeInteger>,
    },
    NeutralizedBullet,
    Omitted {
        scope: OmissionScope,
        #[serde(rename = "fallbackToParagraph")]
        fallback_to_paragraph: bool,
        diagnostic: Option<Diagnostic>,
    },
    Unresolved {
        diagnostic: Diagnostic,
    },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberingConstituent {
    pub editorial_paragraph: SafeInteger,
    pub placement: SafeInteger,
    pub source: SourceRef,
    pub properties: BTreeMap<String, String>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListMarker {
    /// Other native constituents of the same resolved marker, including conflicting instructions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_constituents: Vec<NumberingConstituent>,
    pub paragraph: SafeInteger,
    pub editorial_paragraph: SafeInteger,
    pub numbering_scope: NumberingScope,
    pub counter: Option<SafeInteger>,
    pub container: ListContainer,
    pub source: SourceRef,
    pub placement: SafeInteger,
    pub properties: BTreeMap<String, String>,
    pub disposition: MarkerDisposition,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListAnalysis {
    pub mapped: MappedId,
    pub method: &'static str,
    pub lists: Vec<SemanticList>,
    pub markers: Vec<ListMarker>,
    pub omitted_numbers: SafeInteger,
    pub neutralized_bullets: SafeInteger,
}
impl ListAnalysis {
    /// Unresolved instructions remain inspectable. A final projection must satisfy this gate.
    pub fn validate(&self) -> Result<(), EngineError> {
        for marker in &self.markers {
            if let MarkerDisposition::Unresolved { diagnostic } = &marker.disposition {
                return Err(EngineError::Diagnostic(Box::new(diagnostic.clone())));
            }
        }
        Ok(())
    }
}

mod projection;
pub use projection::*;

mod extensions;
pub use extensions::*;
