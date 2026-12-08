"""Collect notices from the pinned build inputs and local public package artifacts."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tomllib

root = Path(__file__).resolve().parents[1]
dest = Path(sys.argv[1])
shutil.copytree(root / "notices", dest)
base = root / "rust/crates/core"
for source, name in [
    (base/"data/fontmaps/NOTICE.md", "fontmap-history.md"),
    (base/"data/fontmaps/sources.json", "fontmap-sources.json"),
    (base/"data/fontmaps/LICENSE-idml2xml.md", "LICENSE-idml2xml.md"),
    (base/"src/math/mtef/LICENSE-mathtype", "LICENSE-mathtype.txt"),
]:
    shutil.copyfile(source, dest/name)
for name in ("property-map", "pantone"):
    data = json.loads((base/f"data/{name}.json").read_bytes())
    (dest/f"LICENSE-{name}.txt").write_text(data["source"]["notice"])

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

assert digest(dest/"LICENSE-fontmaps.txt") == "b46bf92e7f4791cc990c3b18c27492eeb4ed805e26d72197d81385e0109b5d0e"
assert digest(root/"LICENSE") == "8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef"
def cargo(*args):
    return subprocess.check_output(["cargo", *args], cwd=root/"rust", text=True)
target = "wasm32-unknown-unknown"
# metadata resolves the full workspace, including crates outside the packaged
# WASM target. Populate this host's cache independently of the Docker build.
cargo("fetch", "--locked")
tree = cargo("tree", "--offline", "--locked", "-p", "idmlflow-wasm", "--target", target, "-e", "normal,build",
             "--prefix", "none", "--format", "{p}")
used = set(re.findall(r"^([\w.-]+) v([0-9.]+)", tree, re.M))
metadata = json.loads(cargo("metadata", "--offline", "--locked", "--format-version", "1", "--filter-platform", target))
lock = tomllib.loads((root/"rust/Cargo.lock").read_text())
checksums = {(p["name"],p["version"]):p["checksum"] for p in lock["package"] if "checksum" in p}
records = []
def notice_files(directory):
    return [p for p in sorted(directory.iterdir()) if p.is_file() and
            re.match(r"^(license|licence|copying|copyright|notice|unlicense)([.-]|$)",p.name,re.I)]

for pkg in metadata["packages"]:
    key = (pkg["name"],pkg["version"])
    if key not in used or not pkg["source"]:
        continue
    directory = Path(pkg["manifest_path"]).parent
    label = "-".join(key)
    notices = notice_files(directory)
    for licenses in ("licenses","LICENSES"):
        if (directory/licenses).is_dir():
            notices.extend(p for p in sorted((directory/licenses).rglob("*")) if p.is_file())
    if pkg.get("license_file"):
        notices.append(directory/pkg["license_file"])
    if not notices:
        raise ValueError("missing crate license text: " + label)
    names=[]
    for path in dict.fromkeys(notices):
        name = "cargo/"+label+"/"+str(path.relative_to(directory))
        (dest/name).parent.mkdir(parents=True,exist_ok=True)
        shutil.copyfile(path,dest/name)
        names.append(name)
    records.append(dict(name=key[0], version=key[1], checksum=checksums[key],license=pkg["license"], notices=names))
if set((p["name"],p["version"]) for p in records) != used & checksums.keys():
    raise ValueError("incomplete Rust notice inventory")
(dest/"cargo.json").write_text(json.dumps(records,indent=2)+"\n")
sysroot = Path(subprocess.check_output(["rustc","--print","sysroot"],cwd=root/"rust",text=True).strip())
rustdoc = sysroot/"share/doc/rust"
shutil.copyfile(rustdoc/"COPYRIGHT-library.html",dest/"Rust-standard-library.html")
shutil.copytree(rustdoc/"licenses",dest/"rust-licenses")
# Inspect the pinned public closure recursively relative to each pnpm package.
registry=[]
def js(name, pin, parent):
    directory=(parent/"node_modules"/name).resolve()
    pkg=json.loads((directory/"package.json").read_bytes())
    if pkg["name"]!=name or pkg["version"]!=pin:
        raise ValueError("unexpected installed dependency: "+name)
    if any(p["name"]==name and p["version"]==pin for p in registry):
        return
    folder=dest/"registry"/(name.replace("/","-")+"-"+pin)
    folder.mkdir(parents=True)
    notices=notice_files(directory)
    if name=="@cfworker/json-schema": notices.append(dest/"LICENSE-cfworker.txt")
    if name=="saxes": notices.append(dest/"LICENSE-saxes.txt")
    if not notices: raise ValueError("missing JS notices: "+name)
    for path in notices: shutil.copyfile(path,folder/path.name)
    registry.append(dict(name=name,version=pin,license=pkg["license"]))
    for dep in pkg.get("dependencies",{}):
        modules=next(p for p in directory.parents if p.name=="node_modules")
        dep_pkg=json.loads((modules/dep/"package.json").read_bytes())
        js(dep,dep_pkg["version"],modules.parent)
for name,pin in json.loads((root/"package.json").read_text())["dependencies"].items():
    js(name,pin,root)
(dest/"registry.json").write_text(json.dumps(registry,indent=2)+"\n")
