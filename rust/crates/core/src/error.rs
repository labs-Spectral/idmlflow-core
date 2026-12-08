use crate::{Diagnostic, Locator, ResourceNeed, Severity};
use serde::Serialize;
use std::fmt;

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum EngineError {
    Diagnostic(Box<Diagnostic>),
    #[cfg_attr(feature = "contract-schema", schemars(with = "RequiredResources"))]
    #[serde(serialize_with = "serialize_need")]
    ResourceRequired(Vec<ResourceNeed>),
}
#[derive(Serialize)]
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
enum ResourceCode {
    #[serde(rename = "resource_required")]
    Required,
}
#[derive(Serialize)]
#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
struct RequiredResources<'a> {
    code: ResourceCode,
    needs: &'a [ResourceNeed],
}
fn serialize_need<S: serde::Serializer>(needs: &[ResourceNeed], s: S) -> Result<S::Ok, S::Error> {
    RequiredResources {
        code: ResourceCode::Required,
        needs,
    }
    .serialize(s)
}

impl EngineError {
    pub fn code(&self) -> &str {
        match self {
            Self::Diagnostic(d) => &d.code,
            Self::ResourceRequired(_) => "resource_required",
        }
    }
    pub(crate) fn new(code: &str, phase: &str, message: impl Into<String>) -> Self {
        Self::Diagnostic(Box::new(Diagnostic {
            severity: Severity::Error,
            phase: phase.into(),
            code: code.into(),
            message: message.into(),
            part: None,
            locator: None,
        }))
    }
    pub(crate) fn input(msg: impl Into<String>) -> Self {
        Self::new("invalid_package", "open", msg)
    }
    pub(crate) fn limit(what: &str) -> Self {
        Self::new("limit_exceeded", "open", what)
    }
    pub(crate) fn handle() -> Self {
        Self::new(
            "invalid_handle",
            "session",
            "Unknown, expired or foreign handle",
        )
    }
    pub fn diagnostic(&self) -> Option<&Diagnostic> {
        match self {
            Self::Diagnostic(d) => Some(d),
            Self::ResourceRequired(_) => None,
        }
    }
    pub(crate) fn set_locator(&mut self, loc: Option<Locator>) {
        if let Self::Diagnostic(d) = self {
            d.locator = loc;
        }
    }
    pub(crate) fn in_part(mut self, path: &str) -> Self {
        if let Self::Diagnostic(d) = &mut self {
            d.part = Some(path.into());
        }
        self
    }
}
impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Diagnostic(d) => write!(f, "{}: {}", d.code, d.message),
            Self::ResourceRequired(needs) => {
                write!(f, "resource_required: {} resource(s)", needs.len())
            }
        }
    }
}
impl std::error::Error for EngineError {}
