//! Time repeated native calls in one engine on the same qualification input as the Workers.
use idmlflow_core::{CompatibilityOptions, Engine, FontMap, InspectOptions, Limits};
use serde_json::json;
use std::io::{Read, stdin};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let limits: Limits = serde_json::from_str(&std::env::args().nth(1).ok_or("missing limits")?)?;
    let mut input = Vec::new();
    stdin().read_to_end(&mut input)?;
    let mut engine = Engine::new();
    if let Some(config) = std::env::args().nth(2) {
        let (options, maps): (CompatibilityOptions, Vec<FontMap>) = serde_json::from_str(&config)?;
        let doc = engine.open(&input, vec![], limits)?.value;
        let compound = engine.build_compound(doc, options.clone())?.value;
        let sorted = engine.build_sorted(compound, options.clone())?.value;
        let tagged = engine.to_tagged(sorted, options.clone())?.value;
        let result = engine.project_hub_properties_with_fontmaps(tagged, &options, &maps)?;
        println!("{}", serde_json::to_string(&json!({
            "equations": result.value.equations.iter().map(|eq| json!({
                "source": eq.result.source.native_id, "kind": eq.source_kind, "mathml": eq.result.mathml
            })).collect::<Vec<_>>(),
            "diagnostics": result.diagnostics.iter().map(|d| &d.code).collect::<Vec<_>>()
        }))?);
        return Ok(());
    }
    let mut runs = Vec::new();
    for kind in ["cold", "warm", "warm"] {
        let start = Instant::now();
        let doc = engine.open(&input, vec![], limits.clone())?.value;
        let inspection = engine.inspect(doc, InspectOptions::default())?.value;
        let package = serde_json::to_value(engine.package_metadata(doc)?.value)?;
        engine.release(doc)?;
        runs.push(json!({"kind": kind, "ms": start.elapsed().as_secs_f64() * 1000.0,
            "package": package, "sourceIds": inspection.source_ids}));
    }
    println!("{}", serde_json::to_string(&runs)?);
    Ok(())
}
