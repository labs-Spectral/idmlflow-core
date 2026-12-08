//! Generate both directions. Omitted serde defaults and nullable output fields have
//! different contracts, especially for profiles returned as effective options.
use idmlflow_core::*;
use schemars::{JsonSchema, SchemaGenerator, generate::SchemaSettings};
use serde_json::{Map, Value, json};
#[macro_use]
#[path = "../src/operations.rs"]
mod operations;

fn named<T: JsonSchema>(registry: &mut SchemaGenerator, name: &str) -> Value {
    let schema = registry.subschema_for::<T>();
    // Rust aliases such as ResourceManifest disappear under monomorphization.
    // Keep their public names in the SDK while retaining the derived schema.
    if name.chars().all(char::is_alphanumeric) && name != "String" {
        let reference = format!("#/definitions/{name}");
        if schema.get("$ref").and_then(Value::as_str) != Some(&reference) {
            registry
                .definitions_mut()
                .insert(name.into(), schema.to_value());
        }
        json!({ "$ref": reference })
    } else {
        schema.to_value()
    }
}

fn main() {
    let mut input = SchemaSettings::draft07().for_deserialize().into_generator();
    let mut output = SchemaSettings::draft07().for_serialize().into_generator();
    let mut methods = Map::new();
    macro_rules! describe {
        ($($name:ident = $native:ident($($arg:ident: $ty:ty),*) -> $out:ty [$($value:expr),*];)*) => {
            $(methods.insert(stringify!($name).into(), json!({
                "parameters": [$( (stringify!($arg), named::<$ty>(&mut input, stringify!($ty))) ),*],
                "result": named::<$out>(&mut output, stringify!($out)),
            }));)*
        };
    }
    operations!(describe);
    methods.insert(
        "open".into(),
        json!({
            "parameters": [
                ("bytes", json!({"tsType": "Uint8Array"})),
                ("manifest", named::<OpenResources>(&mut input, "OpenResources")),
                ("limits", named::<Limits>(&mut input, "Limits")),
            ],
            "result": named::<DocumentId>(&mut output, "DocumentId")
        }),
    );
    // Other public core contracts that are not themselves Engine method parameters.
    named::<ResourceManifest>(&mut input, "ResourceManifest");
    named::<ResourceId>(&mut input, "ResourceId");
    named::<EquationInput>(&mut input, "EquationInput");
    named::<MathOptions>(&mut input, "MathOptions");
    named::<TransformParameters>(&mut input, "TransformParameters");
    named::<Versions>(&mut output, "Versions");
    named::<EngineError>(&mut output, "EngineError");
    named::<OperationOutput<Value>>(&mut output, "OperationOutput");
    let defs =
        |registry: &mut SchemaGenerator| json!({ "definitions": registry.take_definitions(true) });
    println!(
        "{}",
        json!({"input":defs(&mut input),"output":defs(&mut output),"methods":methods})
    );
}
