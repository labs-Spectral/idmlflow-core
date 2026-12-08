//! Version 1 phase documents borrow the live model. Patches only name editable fields.
//! Handles bind the patch to a session and the generation binds it to a single adoption.
use super::*;

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseDocument<'a> {
    pub schema_version: u32,
    pub stage: StageRef,
    pub generation: SafeInteger,
    pub data: PhaseData<'a>,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
#[serde(
    tag = "phase",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PhaseData<'a> {
    Compound {
        document: &'a CompoundDocument,
        parts: BTreeMap<&'a str, &'a crate::XmlArena>,
        content: Vec<ContentField>,
        references: Vec<PartReference>,
        before_workspace_filter: WorkspaceBoundary,
    },
    Sorted {
        document: &'a ResolvedSource,
    },
    Tagged {
        document: &'a TaggedDocument,
    },
    Hub {
        xml: &'a str,
    },
    Editorial {
        document: &'a EditorialDocument,
    },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize)]
pub struct ContentField {
    pub source: SourceRef,
    pub text: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize)]
pub struct PartReference {
    pub source: SourceRef,
    pub src: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PhasePatch {
    pub schema_version: u32,
    pub stage: StageRef,
    pub generation: SafeInteger,
    pub patch: PhaseChanges,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "phase",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PhaseChanges {
    Compound {
        #[serde(default)]
        edits: Vec<CompoundEdit>,
        workspace: Option<Vec<WorkspaceDecision>>,
    },
    Sorted {
        options: CompatibilityOptions,
        workspace: Vec<WorkspaceDecision>,
    },
    Tagged {
        attributes: Vec<TaggedAttributeEdit>,
    },
    Hub {
        language: String,
    },
    Editorial {
        paragraph_styles: Vec<ParagraphStyleEdit>,
    },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum CompoundEdit {
    SetContent { source: SourceRef, text: String },
    SetPartReference { source: SourceRef, src: String },
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaggedAttributeEdit {
    pub node: SafeInteger,
    pub attribute: TaggedAttribute,
    pub value: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaggedAttribute {
    Lang,
    Role,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ParagraphStyleEdit {
    pub placement: SafeInteger,
    pub source: SourceRef,
    pub style: Option<StyleKey>,
}

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ModifyRequest {
    /// Output budget already occupied by companion artifacts owned by the caller.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reserved_artifact_bytes: Option<SafeInteger>,
    pub transforms: Vec<TransformCall>,
    pub sources: Vec<AdditionalSource>,
    pub export: ModifyExport,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ModifyExport {
    pub disable_images: Option<bool>,
    pub output_directory: String,
}
impl Default for ModifyExport {
    fn default() -> Self {
        Self {
            disable_images: None,
            output_directory: "document.idml.out/".into(),
        }
    }
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdditionalSource {
    pub name: String,
    pub xml: String,
}
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransformCall {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub parameters: TransformParameters,
}
pub type TransformParameters = BTreeMap<String, TransformParameter>;
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TransformParameter {
    Boolean(bool),
    Integer(SafeInteger),
    Text(String),
}
