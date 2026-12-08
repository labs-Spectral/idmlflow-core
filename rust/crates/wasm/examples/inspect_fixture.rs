//! Native receipt for exactly the ZIP bytes, manifest and limits passed to WASM.
use idmlflow_core::{Engine, InspectOptions};
use std::io::{Read, stdin};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let manifest = serde_json::from_str(&args.next().ok_or("missing manifest")?)?;
    let limits = serde_json::from_str(&args.next().ok_or("missing limits")?)?;
    let mut bytes = Vec::new();
    stdin().read_to_end(&mut bytes)?;
    let mut engine = Engine::new();
    let id = engine.open(&bytes, manifest, limits)?.value;
    let output = engine.inspect(id, InspectOptions::default())?;
    println!("{}", serde_json::to_string(&output)?);
    Ok(())
}
