use serde_json::Value;
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

struct Book {
    path: PathBuf,
    root: PathBuf,
}
impl Book {
    fn new() -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let path = std::env::temp_dir().join(format!(
            "idmlflow cli test {} {}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let result = Command::new("node")
            .args(["tests/node/fixtures/cli-book.mjs"])
            .arg(&path)
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Self { path, root }
    }
    fn command(&self, verb: &str, input: &str, out: &str) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_idmlflow"));
        cmd.current_dir(&self.path)
            .env("IDMLFLOW_PACKAGE_ROOT", &self.root)
            .args([
                verb,
                "--input",
                input,
                "--output-dir",
                out,
                "--limits",
                "limits.json",
            ]);
        if verb == "convert" {
            cmd.args([
                "--mapping",
                "mapping.json",
                "--format",
                "markdown",
                "--pandoc-wasm",
            ])
            .arg(self.root.join("assets/pandoc/pandoc.wasm"));
        }
        cmd
    }
    fn read(&self, path: &str) -> Vec<u8> {
        fs::read(self.path.join(path)).unwrap()
    }
}
impl Drop for Book {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.path).unwrap();
    }
}
fn success(o: Output) {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn names(p: &Path) -> Vec<String> {
    let mut v: Vec<_> = fs::read_dir(p)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn cli_exports_collection_without_overwrite() {
    let b = Book::new();
    let original = b.read("assembly/Book.idml");
    let zip_hash = hash(&b.read("Collection.zip"));
    success(
        b.command("convert", "Collection.zip", "out")
            .output()
            .unwrap(),
    );
    assert_eq!(names(&b.path.join("out")), ["Book", "Second"]);
    for name in ["Book", "Second"] {
        let dir = b.path.join("out").join(name);
        let document = fs::read(dir.join("document.md")).unwrap();
        let receipt: Value =
            serde_json::from_slice(&fs::read(dir.join("receipt.json")).unwrap()).unwrap();
        let manifest: Value =
            serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(receipt["artifact"]["sha256"], hash(&document));
        assert_eq!(receipt["math"][0]["tex"], r"\frac{x}{2}");
        assert_eq!(manifest["sourceHash"], hash(&original));
        assert_eq!(
            manifest["settings"]["limits"],
            serde_json::from_slice::<Value>(&b.read("limits.json")).unwrap()
        );
        let media: Vec<_> = receipt["media"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["filename"].as_str().map(|name| (m, name)))
            .collect();
        assert_eq!(media.len(), 2);
        for (m, name) in media {
            assert_eq!(m["sha256"], hash(&fs::read(dir.join(name)).unwrap()));
            assert!(String::from_utf8_lossy(&document).contains(name));
        }
    }
    let dest = b.path.join("collision/Book");
    fs::create_dir_all(&dest).unwrap();
    let inode = fs::metadata(&dest).unwrap().ino();
    assert!(
        !b.command("convert", "assembly", "collision")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::metadata(&dest).unwrap().ino(), inode);
    assert!(names(&dest).is_empty());
    assert!(
        b.path.join("collision/Second/document.md").is_file(),
        "book errors are localized"
    );
    assert_eq!(hash(&original), hash(&b.read("assembly/Book.idml")));
    assert_eq!(zip_hash, hash(&b.read("Collection.zip")));
}
#[test]
fn native_cli_uses_same_mapping() {
    let b = Book::new();
    fs::remove_file(b.path.join("assembly/Second.idml")).unwrap();
    // A launcher may ignore SIGCHLD. The native supervisor must still own and
    // reap each helper before returning the same qualified book.
    use std::os::unix::process::CommandExt;
    let mut cmd = b.command("convert", "assembly", "out");
    unsafe {
        cmd.pre_exec(|| {
            if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    success(cmd.output().unwrap());
    let receipt: Value = serde_json::from_slice(&b.read("out/Book/receipt.json")).unwrap();
    let evidence: Value = serde_json::from_slice(
        &fs::read(b.root.join("tests/fixtures/writers/expected.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["modelHash"], evidence["nativeModelHash"]);
    let expected = &evidence["markdown"];
    assert_eq!(receipt["profileHash"], expected["profileHash"]);
    assert_eq!(hash(&b.read("out/Book/document.md")), expected["sha256"]);
    assert!(String::from_utf8_lossy(&b.read("out/Book/document.md")).contains("# Meridian Atlas"));
}

#[test]
fn cli_cancellation_publishes_no_partial() {
    let b = Book::new();
    let mut child = b
        .command("convert", "assembly", "out")
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !b.path.join("out").is_dir() {
        assert!(Instant::now() < deadline && child.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGINT) }, 0);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Conversion interrupted"));
    assert!(names(&b.path.join("out")).is_empty());
}

#[test]
fn compatibility_commands_materialize_engine_artifacts_without_pandoc() {
    let b = Book::new();
    for verb in ["inspect", "hub", "docbook", "styles", "modify"] {
        success(
            b.command(verb, "assembly/Book.idml", verb)
                .output()
                .unwrap(),
        );
    }
    for (verb, files) in [
        ("hub", vec!["hub.xml", "Statistics.xhtml"]),
        (
            "styles",
            vec![
                "styles.css",
                "styles.ods",
                "styles-template.json",
                "styles-coverage.json",
            ],
        ),
        ("modify", vec!["modified.idml", "modify-report.json"]),
    ] {
        for file in files {
            assert!(!b.read(&format!("{verb}/Book/{file}")).is_empty());
        }
    }
    success(
        b.command("inspect", "modify/Book/modified.idml", "reread")
            .output()
            .unwrap(),
    );
    assert!(
        names(&b.path.join("docbook/Book"))
            .iter()
            .any(|x| x.ends_with(".xml"))
    );
    let inspection: Value =
        serde_json::from_slice(&b.read("inspect/Book/inspection.json")).unwrap();
    assert!(
        !inspection["value"]["sourceIds"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn archive_names_match_utf8_flags_cp437_and_reject_ambiguous_members() {
    let b = Book::new();
    let script = r#"from pathlib import Path
from zipfile import ZipFile,ZipInfo
class Name(ZipInfo):
 def _encodeFilenameFlags(self):
  return self.raw, self.flag_bits | self.flag
root=Path('.')
for fixture,rows in [('names',[(b'Br\x82viaire.idml',0),('Édition.idml'.encode(),0x800)]),('duplicate',[(b'Br\x82viaire.idml',0),('Bréviaire.idml'.encode(),0x800)]),('outside',[(b'../Book.idml',0)]),('invalid',[(b'Br\x82v.idml',0x800)])]:
 with ZipFile(root/(fixture+'.zip'),'w') as z:
  for n,(raw,flag) in enumerate(rows):
   name=Name(str(n));name.raw=raw;name.flag=flag
   z.writestr(name,(root/'assembly/Book.idml').read_bytes())
"#;
    success(
        Command::new("python3")
            .args(["-c", script])
            .current_dir(&b.path)
            .output()
            .unwrap(),
    );
    success(b.command("inspect", "names.zip", "named").output().unwrap());
    assert_eq!(names(&b.path.join("named")), ["Bréviaire", "Édition"]);
    for bad in ["duplicate", "outside", "invalid"] {
        assert!(
            !b.command("inspect", &format!("{bad}.zip"), bad)
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(!b.path.join(bad).exists());
    }
}

#[test]
fn collection_names_preserve_canonically_distinct_sources_and_fit_the_volume() {
    let b = Book::new();
    let script = r#"from zipfile import ZipFile
from pathlib import Path
with ZipFile('names.zip','w') as z:
 for name in ['A/Édition','B/E\u0301dition','A/'+'x'*251,'B/'+'x'*251]:
  z.writestr(name+'.idml',Path('assembly/Book.idml').read_bytes())
"#;
    success(
        Command::new("python3")
            .args(["-c", script])
            .current_dir(&b.path)
            .output()
            .unwrap(),
    );
    success(b.command("inspect", "names.zip", "names").output().unwrap());
    let books = names(&b.path.join("names"));
    assert_eq!(books.len(), 4);
    let mut source = vec![];
    for dir in &books {
        let m: Value =
            serde_json::from_slice(&b.read(&format!("names/{dir}/manifest.json"))).unwrap();
        source.push(m["source"].as_str().unwrap().to_owned());
    }
    assert!(
        source.contains(&"A/Édition.idml".into())
            && source.contains(&"B/E\u{301}dition.idml".into())
    );
    success(
        b.command("inspect", "names.zip", "repeat")
            .output()
            .unwrap(),
    );
    assert_eq!(books, names(&b.path.join("repeat")));
    assert!(
        !b.command("inspect", "names.zip", "names")
            .output()
            .unwrap()
            .status
            .success()
    );
}
#[test]
fn default_compatibility_requests_are_recorded() {
    let b = Book::new();
    for (verb, field) in [
        ("docbook", "linebreaks"),
        ("modify", "transforms"),
        ("styles", "outputs"),
    ] {
        success(
            b.command(verb, "assembly/Book.idml", verb)
                .output()
                .unwrap(),
        );
        let m: Value =
            serde_json::from_slice(&b.read(&format!("{verb}/Book/manifest.json"))).unwrap();
        if verb == "modify" {
            assert_eq!(
                m["settings"]["request"]["export"]["disableImages"],
                m["settings"]["artifacts"][0]["effectiveOptions"]["values"]["disable-images"]
            );
            assert!(m["settings"]["request"]["export"]["disableImages"].is_boolean());
        }
        assert!(
            m["settings"]["request"].get(field).is_some(),
            "missing {verb} effective request"
        );
    }
}

#[test]
fn deep_relative_output_cleans_shells_on_commit_and_refusal() {
    let book = Book::new();
    let script = r#"
import os, subprocess, sys
binary, source, limits = sys.argv[1:]
component = 'd' * 210
depth = 0
limit = os.pathconf('.', 'PC_PATH_MAX')
assert limit > 0
try:
    while depth * (len(component) + 1) <= limit:
        os.mkdir(component)
        os.chdir(component)
        depth += 1
    command = [binary, 'inspect', '--input', source, '--limits', limits, '--output-dir', 'out']
    success = subprocess.run(command, capture_output=True, text=True, timeout=30)
    assert success.returncode == 0, success.stderr
    after_success = sorted(os.listdir('out'))
    book = os.stat('out/Book')
    assert sorted(os.listdir('out/Book')) == ['inspection.json', 'manifest.json']
    collision = subprocess.run(command, capture_output=True, text=True, timeout=30)
    assert collision.returncode != 0 and 'File exists' in collision.stderr, collision.stderr
    assert os.path.samestat(book, os.stat('out/Book'))
    after_collision = sorted(os.listdir('out'))
    assert after_success == after_collision == ['Book'], (after_success, after_collision, success.stderr, collision.stderr)
finally:
    if os.path.isdir('out'):
        import shutil
        shutil.rmtree('out')
    for _ in range(depth):
        os.chdir('..')
        os.rmdir(component)
"#;
    success(
        Command::new("python3")
            .args(["-c", script, env!("CARGO_BIN_EXE_idmlflow")])
            .arg(book.path.join("assembly/Book.idml"))
            .arg(book.path.join("limits.json"))
            .current_dir(&book.path)
            .output()
            .unwrap(),
    );
}
