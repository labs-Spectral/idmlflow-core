//! The synchronous ABI carries serde JSON and takes package bytes through a typed array.
#![forbid(unsafe_code)]

use idmlflow_core::*;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Write};
use wasm_bindgen::prelude::*;
#[macro_use]
mod operations;

#[derive(Serialize)]
struct Failure {
    error: EngineError,
}

fn invalid(message: impl ToString) -> EngineError {
    EngineError::Diagnostic(Box::new(Diagnostic {
        phase: "bindings".into(),
        severity: Severity::Error,
        code: "invalid_contract".into(),
        message: message.to_string(),
        part: None,
        locator: None,
    }))
}

fn arguments<T: DeserializeOwned>(json: &str) -> Result<T, EngineError> {
    serde_json::from_str(json).map_err(invalid)
}

// First count into a scalar. The second pass has an exact, non-growing destination.
fn bounded_json<T: Serialize>(value: &T, limit: usize) -> Option<String> {
    struct Counter {
        size: usize,
        limit: usize,
    }
    impl Write for Counter {
        fn write(&mut self, input: &[u8]) -> io::Result<usize> {
            if input.len() > self.limit - self.size {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.size += input.len();
            Ok(input.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter { size: 0, limit };
    serde_json::to_writer(&mut counter, value).ok()?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(counter.size).ok()?;
    bytes.resize(counter.size, 0);
    let mut destination = bytes.as_mut_slice();
    serde_json::to_writer(&mut destination, value).ok()?;
    if !destination.is_empty() {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn encode<T: Serialize>(result: EngineResult<T>, limit: u32) -> String {
    match result {
        Ok(output) => bounded_json(&output, limit as usize),
        Err(error) => bounded_json(&Failure { error }, limit as usize),
    }
    .unwrap_or_default() // Empty is the allocation-free limit signal; JSON is never empty.
}
#[wasm_bindgen]
pub struct RawEngine(Engine);

#[wasm_bindgen]
impl RawEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self(Engine::new())
    }

    pub fn open(&mut self, bytes: &js_sys::Uint8Array, json: &str, limit: u32) -> String {
        encode(
            arguments(json).and_then(|(manifest, limits): (OpenResources, Limits)| {
                // TypedArray's JS length is a Number; its u32 binding wraps for arrays >= 4 GiB.
                let size = js_sys::Reflect::get(bytes, &JsValue::from_str("byteLength"))
                    .ok()
                    .and_then(|n| n.as_f64())
                    .ok_or_else(|| invalid("Expected package bytes"))?
                    as u64;
                limits.check_package_bytes(size)?;
                let length = usize::try_from(size)
                    .map_err(|_| invalid("Package exceeds WASM address space"))?;
                let mut owned = Vec::new();
                owned
                    .try_reserve_exact(length)
                    .map_err(|_| invalid("Unable to allocate package buffer"))?;
                owned.resize(length, 0);
                bytes.copy_to(&mut owned);
                self.0.open_with_resources(&owned, manifest, limits)
            }),
            limit,
        )
    }

    pub fn call(&mut self, method: &str, json: &str, limit: u32) -> String {
        macro_rules! dispatch {
            ($($name:ident = $native:ident($($arg:ident: $ty:ty),*) -> $out:ty [$($value:expr),*];)*) => {
                match method {
                    $(stringify!($name) => encode(arguments(json).and_then(|($($arg,)*): ($($ty,)*)|
                        {
                            let result: EngineResult<$out> = self.0.$native($($value),*);
                            result
                        }), limit),)*
                    _ => encode::<()>(Err(invalid("Unknown operation")), limit),
                }
            };
        }
        operations!(dispatch)
    }
}

impl Default for RawEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_wire_is_counted_before_the_return_buffer_is_allocated() {
        let text = "\n\0\"\\é".repeat(8192);
        let expected = serde_json::to_string(&text).unwrap();
        assert!(bounded_json(&text, expected.len() - 1).is_none());
        assert_eq!(bounded_json(&text, expected.len()).unwrap(), expected);
        assert!(
            bounded_json(
                &Failure {
                    error: invalid(text)
                },
                0
            )
            .is_none()
        );
    }
}
