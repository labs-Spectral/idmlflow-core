use super::*;

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectionFormat {
    #[default]
    Ast,
    Markdown,
    Docx,
    Odt,
    Epub,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DefinitionRelation {
    pub editorial: EditorialId,
    pub term: SafeInteger,
    pub definitions: Vec<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawContract {
    pub format: String,
    pub adapter_version: String,
}
/// Explicit metadata values. Rich values refer to retained editorial paragraphs of this generation.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", deny_unknown_fields)]
pub enum ProjectionMetadata {
    MetaMap(BTreeMap<String, ProjectionMetadata>),
    MetaList(Vec<ProjectionMetadata>),
    MetaBool(bool),
    MetaString(String),
    MetaInlines(ProjectionParagraph),
    MetaBlocks(Vec<ProjectionParagraph>),
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectionParagraph {
    pub editorial: EditorialId,
    pub paragraph: SafeInteger,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ProjectionTarget {
    pub profile_version: u32,
    pub format: ProjectionFormat,
    pub standalone: bool,
    pub omit_numbers: Vec<OmitGeneratedNumber>,
    pub definitions: Vec<DefinitionRelation>,
    pub raw_contracts: Vec<RawContract>,
    pub metadata: BTreeMap<String, ProjectionMetadata>,
    pub unavailable_resources: BTreeMap<ResourceId, MediaPlaceholder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_conversion: Option<ImageConversionPolicy>,
    /// Shared manifests require placement evidence for the full member path.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub require_qualified_media_path: bool,
}
impl Default for ProjectionTarget {
    fn default() -> Self {
        Self {
            profile_version: 1,
            format: ProjectionFormat::Ast,
            standalone: true,
            omit_numbers: vec![],
            definitions: vec![],
            raw_contracts: vec![],
            metadata: BTreeMap::new(),
            unavailable_resources: BTreeMap::new(),
            image_conversion: None,
            require_qualified_media_path: false,
        }
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MathOccurrence {
    pub index: SafeInteger,
    pub resolved_field: Option<SafeInteger>,
    pub owner: SafeInteger,
    pub placement: SafeInteger,
    pub boundary: SafeInteger,
    pub source: SourceRef,
    pub mathml_hash: String,
    pub mode: MathDisplay,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MathRequest {
    pub source_kind: MathSourceKind,
    pub diagnostics: Vec<Diagnostic>,
    pub occurrence: MathOccurrence,
    pub mathml: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MathConversionStatus {
    Qualified,
    Failed,
    TextFallback,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MathSupplement {
    pub preparation: PreparationId,
    pub generation: SafeInteger,
    pub model_hash: String,
    pub profile_hash: String,
    pub occurrence: MathOccurrence,
    pub status: MathConversionStatus,
    pub converter: String,
    pub converter_version: String,
    pub tex: String,
    pub diagnostics: Vec<Diagnostic>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageConversionRecipe {
    #[serde(rename = "tiff-to-png-v1")]
    TiffToPngV1,
    #[serde(rename = "psd-to-png-v1")]
    PsdToPngV1,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageConversionPolicy {
    #[serde(rename = "tiff-to-png-v1")]
    TiffToPngV1,
    #[serde(rename = "psd-to-png-v1")]
    PsdToPngV1,
    #[serde(rename = "tiff-and-psd-to-png-v1")]
    TiffAndPsdToPngV1,
}
impl ImageConversionPolicy {
    pub(crate) fn tiff(self) -> bool {
        matches!(self, Self::TiffToPngV1 | Self::TiffAndPsdToPngV1)
    }

    pub(crate) fn psd(self) -> bool {
        matches!(self, Self::PsdToPngV1 | Self::TiffAndPsdToPngV1)
    }
}
/// Color interpretation of the admitted, saved PSD composite.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PsdCompositeMode {
    Bitmap,
    Grayscale,
    Rgb,
    Cmyk,
}
/// Offsets into the hash-bound PSD and the transparency semantics of its saved composite.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PsdComposite {
    pub layer_section_offset: SafeInteger,
    pub composite_offset: SafeInteger,
    pub layer_count: SafeInteger,
    pub alpha: bool,
    /// RGB is implicit in descriptors produced by SDK 0.6.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<PsdCompositeMode>,
    /// Photoshop's saved Gray composite is blended against white at partial alpha.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub white_matte: Option<bool>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageConversionRequest {
    pub index: SafeInteger,
    pub source: SourceRef,
    pub origin: MediaOrigin,
    pub source_media_type: String,
    pub source_sha256: String,
    pub source_byte_length: SafeInteger,
    pub width: SafeInteger,
    pub height: SafeInteger,
    pub orientation: SafeInteger,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icc_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icc_byte_length: Option<SafeInteger>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_transform: Option<ImageColorTransform>,
    pub recipe: ImageConversionRecipe,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub psd_composite: Option<PsdComposite>,
    /// Canonical base64 for package or embedded originals. Manifest bytes stay with the host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_data: Option<String>,
}
/// Color management performed by the pinned image Worker.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageColorTransform {
    CmykToSrgbV1,
}
/// Caller-supplied provenance and PNG. Native validation checks structure and identity.
/// The host is responsible for verifying and executing the pinned codec.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageDerivativeSupplement {
    pub preparation: PreparationId,
    pub generation: SafeInteger,
    pub model_hash: String,
    pub profile_hash: String,
    pub index: SafeInteger,
    pub source_sha256: String,
    pub recipe: ImageConversionRecipe,
    pub converter: String,
    pub converter_version: String,
    pub asset_sha256: String,
    pub output_sha256: String,
    pub png_base64: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImageDerivativeRefusalReason {
    Decode,
    Budget,
    Timeout,
    Profile,
}
/// A host refusal for a live image derivative request. It never qualifies image bytes.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageDerivativeRefusal {
    pub preparation: PreparationId,
    pub generation: SafeInteger,
    pub model_hash: String,
    pub profile_hash: String,
    pub index: SafeInteger,
    pub source_sha256: String,
    pub reason: ImageDerivativeRefusalReason,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageDerivativeReceipt {
    pub index: SafeInteger,
    pub recipe: ImageConversionRecipe,
    pub source_media_type: String,
    pub source_sha256: String,
    pub source_byte_length: SafeInteger,
    pub output_media_type: String,
    pub output_sha256: String,
    pub output_byte_length: SafeInteger,
    pub width: SafeInteger,
    pub height: SafeInteger,
    pub converter: String,
    pub converter_version: String,
    pub asset_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_transform: Option<ImageColorTransform>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionResource {
    pub placement: SafeInteger,
    pub graphic_node: SafeInteger,
    pub shape_node: SafeInteger,
    pub source: SourceRef,
    pub origin: Option<MediaOrigin>,
    pub matched_by: Option<MediaMatch>,
    pub original_reference: Option<String>,
    pub caption_node: Option<SafeInteger>,
    pub alternative: Option<String>,
    pub placeholder: Option<MediaPlaceholder>,
    /// Exact local path used in Image. Only qualified content obtains an AST path.
    pub path: Option<String>,
    pub media_type: Option<String>,
    pub sha256: Option<String>,
    /// Embedded or package bytes owned by the IDML source. External files stay with the manifest host.
    pub bytes: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub derivation: Option<ImageDerivativeReceipt>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionPreparation {
    pub id: PreparationId,
    pub generation: SafeInteger,
    pub model_hash: String,
    pub profile_hash: String,
    pub target: ProjectionTarget,
    pub resources: Vec<ProjectionResource>,
    pub math_requests: Vec<MathRequest>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub image_requests: Vec<ImageConversionRequest>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionCapability {
    pub construction: String,
    pub occurrences: SafeInteger,
    pub model: ProjectionRepresentation,
    pub ast: ProjectionRepresentation,
    pub outputs: BTreeMap<&'static str, ProjectionOutputCapability>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectionRepresentation {
    Native,
    QualifiedTransformation,
    MetadataRetained,
    NotProjected,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionOutputCapability {
    /// AST-side contract provided to the specified target. Writer evidence is a separate qualification.
    pub representation: ProjectionRepresentation,
    pub requirement: &'static str,
    pub writer_qualified: bool,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionReceipt {
    pub preparation: PreparationId,
    pub source_hash: String,
    pub model_hash: String,
    pub profile_hash: String,
    pub list_analysis: ListAnalysis,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub math_field_rules: BTreeMap<SafeInteger, SafeInteger>,
    pub index_placements: Vec<ProjectionIndexPlacement>,
    pub events: Vec<EditorialEvent>,
    pub paragraphs: Vec<ProjectionParagraphOrigin>,
    pub math: Vec<MathSupplement>,
    pub target: ProjectionTarget,
}
/// A retained native index marker has no Pandoc node; its source-to-topic edge remains addressable.
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionIndexPlacement {
    pub placement: SafeInteger,
    pub source_node: SafeInteger,
    pub source: SourceRef,
    pub source_identity: String,
    pub relationship: ReferenceUse,
    pub topic_node: SafeInteger,
    pub topic: SourceRef,
    pub topic_identity: String,
    pub topic_name: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionParagraphOrigin {
    pub runs: Vec<ProjectionRunOrigin>,
    pub math_fields: Vec<SafeInteger>,
    pub paragraph: SafeInteger,
    pub source: SourceRef,
    pub placement: SafeInteger,
    pub constituents: Vec<SafeInteger>,
    pub source_break: Option<ParagraphBreak>,
    pub note: Option<NoteKind>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionRunOrigin {
    pub source: SourceRef,
    pub placement: SafeInteger,
    pub kind: RunKind,
    pub range: Option<DecodedRange>,
    pub mapping_rules: Vec<SafeInteger>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PandocProjection {
    pub ast: serde_json::Value,
    pub resources: Vec<ProjectionResource>,
    pub capabilities: Vec<ProjectionCapability>,
    pub receipt: ProjectionReceipt,
}
