//! Source-built CLI for local APFS and Linux filesystems supporting exclusive rename.
mod assembly;
mod host;
mod publish;
mod supervisor;
use idmlflow_core::{Limits, PositiveLimit};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[cfg(test)]
static SIGNAL_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
static CANCELLED: AtomicBool = AtomicBool::new(false);
extern "C" fn cancel(_: libc::c_int) {
    CANCELLED.store(true, Ordering::SeqCst)
}
fn check_cancel() -> Result<()> {
    if CANCELLED.load(Ordering::SeqCst) {
        Err("Conversion interrupted".into())
    } else {
        Ok(())
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Budget {
    max_input_bytes: PositiveLimit,
    max_output_bytes: PositiveLimit,
    max_nodes: PositiveLimit,
    max_depth: PositiveLimit,
    max_files: PositiveLimit,
    max_rss_bytes: PositiveLimit,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    schema_version: u32,
    engine: Limits,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pandoc: Option<Budget>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    timeout_ms: Option<PositiveLimit>,
}
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
fn error_details(e: &(dyn std::error::Error + 'static)) -> String {
    if let Some(error) = e.downcast_ref::<idmlflow_core::EngineError>() {
        return serde_json::to_string(error).unwrap_or_else(|_| error.to_string());
    }
    e.to_string()
}
struct Args {
    verb: String,
    values: BTreeMap<String, String>,
}
const USAGE:&str="idmlflow inspect|hub|docbook|styles|modify|convert --input PATH --limits PROFILE.json --output-dir DIRECTORY
  convert --mapping PROFILE.json --format markdown|docx|odt|epub --pandoc-wasm FILE
          [--image-wasm FILE] [--reference-doc FILE] [--target ProjectionTarget.json] [--editorial EditorialProfile.json]
  inspect/hub/docbook/styles/modify [--options CompatibilityOptions.json]
  docbook/styles/modify [--request DocBookOptions|StyleExportRequest|ModifyRequest.json]

Select a folder, an assembly ZIP, or one IDML. A standalone IDML authorizes only its own bytes.
Every book is written to its own directory. Existing names are refused. Local APFS and Linux
filesystems with exclusive directory rename are supported. SIGINT stops uncommitted books.
The invoking user owns staging-directory creation, its private contents and final empty-shell
removal. The selected output directory and established staging containers may be renamed.
If a moved staging name cannot be resolved directly, cleanup scans at most engine.maxEntries
entries in its current parent. Unresolved cleanup stops the collection.
--limits accepts {schemaVersion:1,engine:Limits,pandoc:NodePandocBudget,timeoutMs:positiveInteger}.
Only convert requires pandoc and timeoutMs, Node >=22, a compiled package helper (pnpm build:node),
and the pinned Pandoc 3.9 WASM. The package launcher resolves relative paths from the caller.";
impl Args {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let verb = args.next().ok_or(USAGE)?;
        if !["inspect", "hub", "docbook", "styles", "modify", "convert"].contains(&verb.as_str()) {
            return Err(USAGE.into());
        }
        let mut allowed = vec!["input", "limits", "output-dir"];
        if verb == "convert" {
            allowed.extend([
                "mapping",
                "format",
                "pandoc-wasm",
                "reference-doc",
                "image-wasm",
                "target",
                "editorial",
            ])
        } else {
            allowed.push("options");
            if ["docbook", "styles", "modify"].contains(&verb.as_str()) {
                allowed.push("request")
            }
        }
        let mut values = BTreeMap::new();
        while let Some(flag) = args.next() {
            let key = flag
                .strip_prefix("--")
                .filter(|k| allowed.contains(k))
                .ok_or_else(|| format!("Unknown {verb} option {flag}"))?;
            let value = args
                .next()
                .filter(|s| !s.starts_with("--") && !s.is_empty())
                .ok_or_else(|| format!("Missing {flag} value"))?;
            if values.insert(key.to_owned(), value).is_some() {
                return Err(format!("Duplicate {flag}").into());
            }
        }
        let parsed = Self { verb, values };
        for key in ["input", "limits", "output-dir"] {
            parsed.required(key)?;
        }
        if parsed.verb == "convert" {
            for key in ["mapping", "format", "pandoc-wasm"] {
                parsed.required(key)?;
            }
        }
        Ok(parsed)
    }
    fn required(&self, key: &str) -> Result<&str> {
        self.optional(key)
            .ok_or_else(|| format!("Missing --{key}").into())
    }
    fn optional(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
    fn json<T: DeserializeOwned>(&self, key: &str, max: u64) -> Result<T> {
        let path = Path::new(self.required(key)?);
        Ok(serde_json::from_slice(&assembly::read_file(path, max)?)
            .map_err(|e| format!("{}: {e}", path.display()))?)
    }
    fn json_or<T: DeserializeOwned>(&self, key: &str, max: u64, default: T) -> Result<T> {
        if self.optional(key).is_some() {
            self.json(key, max)
        } else {
            Ok(default)
        }
    }
}
fn run() -> Result<()> {
    let args = Args::parse(env::args().skip(1))?;
    if let Some(path) = env::var_os("IDMLFLOW_INVOCATION_DIR") {
        env::set_current_dir(path)?
    }
    let profile: Profile = args.json("limits", 65536)?;
    if profile.schema_version != 1 {
        return Err("Unsupported limits schemaVersion".into());
    }
    let input = Path::new(args.required("input")?);
    let output = Path::new(args.required("output-dir")?);
    let invocation = host::Invocation::load(&args, &profile)?;
    let assembly = assembly::Assembly::open(input, &profile.engine)?;
    let output = publish::OutputDir::open(output, profile.engine.max_entries.get())?;
    let names = output.checked(|| output.plan(&assembly.documents))?;
    run_collection(assembly.documents.iter().zip(&names), |path, name| {
        output.checked(|| {
            let mut book = host::Book::open(&assembly, path, &profile.engine)?;
            let mut stage = publish::Stage::new(
                &output,
                match &invocation {
                    host::Invocation::Convert(_) => {
                        profile.pandoc.as_ref().unwrap().max_output_bytes.get()
                    }
                    _ => profile.engine.max_artifact_bytes.get(),
                },
            )?;
            let mut settings = match &invocation {
                host::Invocation::Convert(cfg) => book.convert(cfg, &mut stage)?,
                host::Invocation::Compatibility(cfg) => {
                    book.compatibility(cfg, &args.verb, &mut stage)?
                }
            };
            settings["limits"] = serde_json::to_value(&profile)?;
            book.finish(&mut stage, path, &settings)?;
            stage.commit(name)?;
            println!("{}", output.publication(name));
            Ok(())
        })
    })
}
fn run_collection<'a>(
    books: impl Iterator<Item = (&'a String, &'a String)>,
    mut process: impl FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    let mut failed = 0;
    for (path, name) in books {
        check_cancel()?;
        if let Err(e) = process(path, name) {
            eprintln!("{path}: {}", error_details(e.as_ref()));
            if e.is::<supervisor::UnresolvedOwnership>() || e.is::<publish::UnresolvedNamespace>() {
                return Err(e);
            }
            failed += 1
        }
        check_cancel()?;
    }
    if failed > 0 {
        Err(format!("{failed} book(s) failed").into())
    } else {
        Ok(())
    }
}
fn main() {
    if env::args().nth(1).as_deref() == Some("--help") {
        println!("{USAGE}");
        return;
    }
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        // Reserve waitable helper PIDs even when a launcher's SIGCHLD disposition
        // would otherwise discard exit status on this platform.
        libc::sigemptyset(&mut action.sa_mask);
        action.sa_sigaction = libc::SIG_DFL;
        if libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut()) != 0 {
            eprintln!(
                "Cannot own helper exit status: {}",
                std::io::Error::last_os_error()
            );
            std::process::exit(1)
        }
        action.sa_sigaction = cancel as *const () as usize;
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            if libc::sigaction(sig, &action, std::ptr::null_mut()) != 0 {
                eprintln!(
                    "Cannot register cancellation: {}",
                    std::io::Error::last_os_error()
                );
                std::process::exit(1)
            }
        }
    }
    if let Err(e) = run() {
        eprintln!("{}", error_details(e.as_ref()));
        std::process::exit(if CANCELLED.load(Ordering::SeqCst) {
            130
        } else {
            1
        })
    }
}
