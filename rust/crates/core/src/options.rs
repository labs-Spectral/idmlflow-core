use crate::{EffectiveOptions, EngineError, EngineResult, MAX_SAFE_INTEGER, OperationOutput};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Schema {
    Boolean { default: Value },
    String { default: Value },
    OptionalString { default: Value },
    NonnegativeNumber { default: Value },
    RequiredString,
    Replaced { replacement: String },
}
type Registry = BTreeMap<String, BTreeMap<String, Schema>>;
static SCHEMAS: LazyLock<Registry> = LazyLock::new(|| {
    serde_json::from_str(include_str!("profile-options.json")).expect("checked profile registry")
});
impl EffectiveOptions {
    pub fn resolve(entrypoint: &str, mut overrides: BTreeMap<String, Value>) -> EngineResult<Self> {
        let error = |msg: String| EngineError::new("invalid_options", "options", msg);
        let schema = SCHEMAS
            .get(entrypoint)
            .ok_or_else(|| error(format!("Unknown profile {entrypoint}")))?;
        let mut values = BTreeMap::new();
        for (name, spec) in schema {
            let supplied = overrides.remove(name);
            let default = match spec {
                Schema::Replaced { replacement } => {
                    if supplied.is_some() {
                        return Err(error(format!("{name} is replaced by {replacement}")));
                    }
                    continue;
                }
                Schema::RequiredString => None,
                Schema::String { default }
                | Schema::Boolean { default }
                | Schema::OptionalString { default }
                | Schema::NonnegativeNumber { default } => Some(default),
            };
            let value = supplied
                .or_else(|| default.cloned())
                .ok_or_else(|| error(format!("{entrypoint} requires explicit {name}")))?;
            let valid = match spec {
                Schema::RequiredString | Schema::String { .. } => value.is_string(),
                Schema::OptionalString { .. } => value.is_null() || value.is_string(),
                Schema::Boolean { .. } => value.is_boolean(),
                Schema::NonnegativeNumber { .. } => value
                    .as_f64()
                    .is_some_and(|n| (0.0..=MAX_SAFE_INTEGER as f64).contains(&n)),
                Schema::Replaced { .. } => false,
            };
            if !valid {
                return Err(error(format!("Invalid value of {entrypoint}.{name}")));
            }
            values.insert(name.clone(), value);
        }
        if let Some(key) = overrides.keys().next() {
            return Err(error(format!("Unknown option {entrypoint}.{key}")));
        }
        Ok(OperationOutput::new(Self {
            entrypoint: entrypoint.into(),
            values,
        }))
    }
}
