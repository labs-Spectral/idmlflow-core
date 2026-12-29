"""Deterministic regular-file SDK tarballs, verified from one immutable byte snapshot."""
import argparse
import base64
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import stat
import tarfile
import tempfile

MAX_ARCHIVE = 64 * 1024 * 1024
MAX_EXPANDED = 128 * 1024 * 1024
BINARY = "wasm/idmlflow_bg.wasm"
REQUIRED = {
    "package.json": "package", "README.md": "notice", "LICENSE": "notice", "dist/index.js": "javascript",
    "dist/index.d.ts": "declaration", "dist/worker/idml.worker.js": "idml-worker",
    "dist/pandoc/pandoc.worker.js": "pandoc-worker", "dist/node/pandoc-helper.js": "node-helper",
    "wasm/idmlflow.js": "wasm-glue", BINARY: "rust-wasm",
    "wasm/idmlflow.d.ts": "declaration", "wasm/idmlflow_bg.wasm.d.ts": "declaration",
}
VERSION = r"[0-9]+\.[0-9]+\.[0-9]+"
DIGEST = r"[0-9a-f]{64}"
NPM_NAME = "@spectral_labs/idmlflow"
NPM_REGISTRY = "https://registry.npmjs.org/"
NPM_REPOSITORY = {"type": "git", "url": "git+https://github.com/labs-Spectral/idmlflow-core.git"}
NPM_DEPENDENCIES = {
    "@bjorn3/browser_wasi_shim": "0.3.0",
    "@cfworker/json-schema": "4.1.1",
    "@zip.js/zip.js": "2.25.1",
    "parse5": "7.3.0",
    "saxes": "6.0.0",
}
EXPORT_STEMS = {
    ".": "./dist/index",
    "./contracts": "./dist/generated/contracts",
    "./wasm-url": "./dist/wasm/url",
    "./worker": "./dist/worker/runtime",
    "./pandoc": "./dist/pandoc/port",
    "./node": "./dist/node/index",
}
NPM_EXPORTS = {
    key: {"types": stem + ".d.ts", "import": stem + ".js"}
    for key, stem in {**EXPORT_STEMS, "./wasm": "./wasm/idmlflow"}.items()
}
IMAGE_RELEASES = ("0.3.0", "0.4.0", "0.5.0", "0.6.0", "0.6.1", "0.6.2")
IMAGE_EXPORT = {"types": "./dist/images/index.d.ts", "import": "./dist/images/index.js"}
IMAGE_REQUIRED = {
    "dist/images/images.worker.js": "browser-image-worker",
    "dist/node/images.worker.js": "node-image-worker",
    "dist/images/asset-manifest.json": "metadata",
}
IMAGE_MANIFEST = "212ae45f8dffb2814328f9b1ab8a2d3e5443b821474a8aa559faa4d35de31f2e"
IMAGE_NOTICES = {
    "dist/images/upstream/LICENSE": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
    "dist/images/upstream/NOTICE": "253997f509bd6a2397b4cb33a4e6ecd671feec8c09117b03fd698e6e824e2e68",
    "dist/images/upstream/README.md": "2483ed82b05819ec6078074cfb69e8460ae25abcd57434c9b14f598f29f8d1e9",
}
# Release-specific notice pins, independent of the manifest being verified.
# Each dependency entry is also bound by its complete relative path and digest.
NOTICE_FILES = {
    "LICENSE": "8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef",
    "dist/pandoc/upstream/DEPENDENCIES.md": "8c5c8de182989f2cfbeda24a0cd4c2adfde9a22f297916ac795e0daeec799206",
    "dist/pandoc/upstream/LICENSE": "17fe0a85f4cbe8ceceaa069f1a89f376cdea385b7f4d4ff3c42a797005429ebd",
    "dist/pandoc/upstream/PANDOC-COPYING.md": "9d56cac92294e206af026a5502bee0fed77200b08b51ec28aa63c9efda4dcfdd",
    "dist/pandoc/upstream/README.md": "a75e8827ee610e822d9b8a1168f9e530784ba52913e916d1ed629a9860cbc38e",
    "dist/worker/upstream/DEPENDENCIES.md": "6d4fe289c6629bd1408ab79109951978e67203074c859c0c3782151b83e98926",
    "notices/LICENSE-W3C-document-2023.html": "da4071aa09bef11042700e5f190172f4f7d2718a78e6ff76bd336f2cfdcd6fdf",
    "notices/LICENSE-cfworker.txt": "376944252ab78ca6b41aee44ddea8894927ee67891e77e61eb9d59af63e35094",
    "notices/LICENSE-fontmaps.txt": "b46bf92e7f4791cc990c3b18c27492eeb4ed805e26d72197d81385e0109b5d0e",
    "notices/LICENSE-idml2xml-frontend.txt": "62510127f2153e08f8951cb28916d4f47d620d9cfd5d8d57753b5955de8ff9e4",
    "notices/LICENSE-idml2xml.md": "1fd287feccbfb1dfb579d12ff7397d21cff54d3df6989de63ff12444801ed580",
    "notices/LICENSE-mathtype.txt": "51c4e2dc94f0e9816e58a0d6429698af448695cc7686f24f0c5010b98a83d6ae",
    "notices/LICENSE-pantone.txt": "6aefbe81e4f6e45125fb06d7c98861164b3bf02e41fdc3a08a5e0b531548c03e",
    "notices/LICENSE-property-map.txt": "1fd287feccbfb1dfb579d12ff7397d21cff54d3df6989de63ff12444801ed580",
    "notices/LICENSE-saxes.txt": "0fac2374380621b22e6b50451057721a9c52935b02d16d106a9f04897f061d0e",
    "notices/NOTICE.md": "711aa12e2a4aa0d81c3d00b9b43f7e936d125991713859258beac0eb5a7ad881",
    "notices/Rust-standard-library.html": "d93d65853736bde4e8649691233a98848ba709673873aeb39487bc1ca6ee292a",
    "notices/fontmap-history.md": "60662af1cc2fc461f924a3081c1b63a5bfe8a64714b170aab146b6672863663c",
    "notices/fontmap-sources.json": "ded8f4baf2ccfdf318953c95db179a2515ff31bcde80a3fe772caed21db4ea8e",
    "notices/registry.json": "a57b86b674db7230eb190228b8149d6f981b006e68bbc3db6cbe494f5dfc180a",
}
# Each release pins both cargo.json and all shipped Cargo, registry and Rust license files.
NOTICE_PROFILES = {
    **dict.fromkeys(("0.1.4", "0.2.0", "0.3.0", "0.4.0"), (
        "19931e75d33694852ae189af37ca38692e880c57186922884c46ba94e29c4512",
        "2d2abc528b2d9834c966e7093aafd4684918ebdbf54e90d3589eec065de71e99",
    )),
    **dict.fromkeys(("0.5.0", "0.6.0", "0.6.1", "0.6.2"), (
        "4ed5891a425c77cf700eaa110541141f7cfe54809824754bf773f344dfe23216",
        "8bfb308cf7a314498ca269bb6e61fff83823ead5af9728456eb151063d1ae970",
    )),
}

# These repository paths never become archive members or extraction paths.
SOURCE_ONLY = {
    ".gitattributes",
    ".gitignore",
    ".github/ISSUE_TEMPLATE/bug.md",
    ".github/PULL_REQUEST_TEMPLATE.md",
    ".github/workflows/ci.yml",
    "tests/fixtures/synthetic/styles/Stories/Récit.xml",
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def hash_bytes(data):
    return hashlib.sha256(data).hexdigest()


def unique(pairs):
    result = dict(pairs)
    require(len(pairs) == len(result), "duplicate JSON key")
    return result


def safe_name(path):
    require(isinstance(path, str) and len(path) <= 220, "invalid SDK path")
    for part in path.split("/"):
        require(re.fullmatch(r"[A-Za-z0-9_@+-][A-Za-z0-9._@+-]*", part) and not part.endswith("."),
                "invalid SDK path component: " + part)


def role(path):
    if path in REQUIRED:
        return REQUIRED[path]
    if path in IMAGE_REQUIRED:
        return IMAGE_REQUIRED[path]
    if path in {"docs/api.md", "CONTRIBUTING.md"} or (path.startswith("legal/") and path.endswith(".md")):
        return "documentation"
    if (path == "notices/cargo.json" or path in NOTICE_FILES or path in IMAGE_NOTICES
            or path.startswith(("notices/cargo/", "notices/registry/", "notices/rust-licenses/"))):
        return "notice"
    if path.startswith("dist/") and path.endswith(".d.ts"):
        return "declaration"
    if path.startswith("dist/") and path.endswith(".js"):
        return "javascript"
    if path.startswith("dist/") and path.endswith(".json"):
        return "metadata"
    raise ValueError("unexpected package path: " + path)


def package_contract(data, meta):
    pkg = json.loads(data, object_pairs_hook=unique)
    modern = meta["schemaVersion"] == 2
    name = NPM_NAME if modern else "@labs-spectral/idmlflow"
    require(isinstance(pkg, dict) and pkg.get("name") == name and pkg.get("version") == meta["sdkVersion"],
            "unexpected SDK package identity")
    require(pkg.get("license") == "AGPL-3.0-only", "unexpected public SDK package license")
    exports = pkg.get("exports", {})
    if modern:
        require(pkg.keys() == {"name", "version", "type", "license", "engines", "repository",
                              "publishConfig", "exports", "dependencies"}, "unexpected public SDK package fields")
        require(pkg["type"] == "module" and pkg["engines"] == {"node": ">=22"},
                "unexpected public SDK module or host contract")
        require(pkg["repository"] == NPM_REPOSITORY, "unexpected public SDK repository")
        require(pkg["publishConfig"] == {"access": "public", "registry": NPM_REGISTRY},
                "unexpected public SDK publishConfig")
        require(pkg["dependencies"] == NPM_DEPENDENCIES, "unexpected public SDK dependencies")
        expected_exports = {**NPM_EXPORTS, "./images": IMAGE_EXPORT} if meta["sdkVersion"] in IMAGE_RELEASES else NPM_EXPORTS
        require(exports == expected_exports, "unexpected public SDK exports")
    else:
        require(EXPORT_STEMS.keys() <= exports.keys(), "missing required SDK export")
    paths = {row["path"] for row in meta["inventory"]}
    for name, entry in exports.items():
        require(isinstance(entry, dict) and entry.keys() == {"import", "types"}, "invalid export contract")
        directory = "./wasm/" if modern and name == "./wasm" else "./dist/"
        for key, extension in (("import", ".js"), ("types", ".d.ts")):
            path = entry[key]
            require(isinstance(path, str) and path.startswith(directory) and path.endswith(extension)
                    and path.removeprefix("./") in paths, "missing declared SDK export member")
    for key in ("dependencies", "optionalDependencies", "peerDependencies"):
        for name, pin in pkg.get(key, {}).items():
            require(re.fullmatch(r"(@[a-z0-9._-]+/)?[a-z0-9._-]+", name) and re.fullmatch(VERSION, pin),
                    "dependency is not a pinned public registry coordinate")
    require(not any(k in pkg for k in ("scripts", "bundledDependencies", "bundleDependencies", "workspaces")),
            "unexpected package installation behavior")


def inventory(root):
    require(root.is_dir() and not root.is_symlink(), "expected a regular package directory")
    files = {}
    for path in sorted(root.rglob("*")):
        name = path.relative_to(root).as_posix()
        safe_name(name)
        mode = path.lstat().st_mode
        if stat.S_ISDIR(mode):
            continue
        require(stat.S_ISREG(mode), "unexpected nonregular cache member: " + name)
        files[name] = path
    return files


def pack(root, target):
    entries = []
    with target.open("xb") as dest, gzip.GzipFile(filename="", mode="wb", fileobj=dest, mtime=0) as gz:
        with tarfile.open(mode="w|", fileobj=gz, format=tarfile.USTAR_FORMAT) as tar:
            for name, path in inventory(root).items():
                raw = path.read_bytes()
                entry = tarfile.TarInfo("package/" + name)
                entry.size = len(raw)
                entry.mode = 0o644
                tar.addfile(entry, io.BytesIO(raw))
                entries.append(dict(path=name, bytes=len(raw), sha256=hash_bytes(raw), role=role(name)))
    return entries


def publication_contract(meta, published):
    arc = meta["archive"]
    modern = meta["schemaVersion"] == 2
    candidate = not published and meta["channel"] == "unpublished"
    if not candidate:
        release_channel = "npm+github-release" if modern else "github-release"
        require(meta["channel"] == release_channel and type(arc["assetId"]) is int and arc["assetId"] > 0,
                "missing published release asset")
    else:
        require(arc["assetId"] is None, "unpublished candidate must not identify a release asset")
    if modern:
        require(arc.keys() == {"name", "assetId", "bytes", "sha256", "integrity"}
                and isinstance(arc["integrity"], str), "invalid archive integrity pin")
        if candidate:
            require("npm" in meta and meta["npm"] is None, "unpublished candidate must have null npm observations")
        else:
            require(arc["assetId"] <= 2**53 - 1, "invalid published release asset ID")
            require(meta.get("npm") == {"registry": NPM_REGISTRY, "name": NPM_NAME,
                                      "version": meta["sdkVersion"], "integrity": arc["integrity"]},
                    "missing or inconsistent npm observations")


def positions(meta, published):
    schema = meta.get("schemaVersion")
    require(type(schema) is int and schema in (1, 2) and all(
            isinstance(meta.get(key), str) and re.fullmatch(VERSION, meta[key])
            for key in ("sdkVersion", "engineVersion", "wasmBindgenVersion")), "invalid versions")
    require(meta["wasmBindgenVersion"] == "0.2.108", "unsupported binding generator version")
    version = meta["engineVersion"]
    require(version == "0.1.4" or (schema == 2 and version in ("0.2.0", *IMAGE_RELEASES)), "unsupported SDK release")
    require(meta["sdkVersion"] == version, "SDK and engine versions differ")
    revision = meta["source"]["revision"]
    require(isinstance(revision, str) and re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", revision)
            and revision != "0" * len(revision) and
            re.fullmatch(DIGEST, meta["source"]["sha256"]), "invalid source identity")
    inputs = meta["source"]["inputs"]
    require(isinstance(inputs, list) and 0 < len(inputs) <= 4096, "missing build source inventory")
    for row in inputs:
        require(isinstance(row, dict) and row.keys() == {"path", "sha256"}, "invalid source inventory row")
        if row["path"] not in SOURCE_ONLY and (schema != 2 or row["path"] != ".github/workflows/publish.yml"):
            safe_name(row["path"])
        require(re.fullmatch(DIGEST, row["sha256"]), "invalid source digest")
    require([r["path"] for r in inputs] == sorted({r["path"] for r in inputs}), "unordered build sources")
    encoded = json.dumps(inputs, separators=(",", ":"), ensure_ascii=False).encode()
    require(hash_bytes(encoded) == meta["source"]["sha256"], "source inventory digest differs")
    arc = meta["archive"]
    require(arc["name"] == f'idmlflow-sdk-{meta["engineVersion"]}.tgz' and
            type(arc["bytes"]) is int and 0 < arc["bytes"] <= MAX_ARCHIVE and re.fullmatch(DIGEST, arc["sha256"]),
            "invalid archive pin")
    publication_contract(meta, published)
    entries = meta["inventory"]
    require(isinstance(entries, list) and 0 < len(entries) <= 2048, "invalid inventory")
    expected = {}
    for row in entries:
        name = row["path"]
        safe_name(name)
        require(row["role"] == role(name) and type(row["bytes"]) is int and 0 <= row["bytes"] <= MAX_EXPANDED
                and re.fullmatch(DIGEST, row["sha256"]), "invalid member pin: " + name)
        expected[name] = row
    require(len({p.casefold() for p in expected}) == len(entries) and REQUIRED.keys() <= expected.keys(),
            "duplicate or missing SDK member")
    if version in IMAGE_RELEASES:
        require(IMAGE_REQUIRED.keys() <= expected.keys(), "missing SDK image member")
        require(expected["dist/images/asset-manifest.json"]["sha256"] == IMAGE_MANIFEST,
                "altered required image manifest")
    else:
        require(not any(path in IMAGE_REQUIRED or path in IMAGE_NOTICES for path in expected),
                "unexpected image member in historical SDK profile")
    require(meta["binary"] == BINARY and meta["textSnapshot"] == sorted(expected.keys() - {BINARY}),
            "invalid text/binary inventory")
    require(sum(row["bytes"] for row in entries) <= MAX_EXPANDED, "expanded inventory too large")
    cargo_inventory, dependency_digest = NOTICE_PROFILES[version]
    notices = {**NOTICE_FILES, "notices/cargo.json": cargo_inventory}
    if version in IMAGE_RELEASES:
        notices.update(IMAGE_NOTICES)
    for name, digest in notices.items():
        require(name in expected and expected[name]["sha256"] == digest,
                "missing or altered required notice: " + name)
    # UTF-8 lines of "path SHA-256", ordered by the complete path.
    dependency_notices = "".join(
        f"{name} {expected[name]['sha256']}\n" for name in sorted(expected)
        if name.startswith(("notices/cargo/", "notices/registry/", "notices/rust-licenses/"))
    )
    require(hash_bytes(dependency_notices.encode()) == dependency_digest,
            "incomplete or altered dependency notices")
    return expected


def captured_file(path, maximum):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as source:
        info = os.fstat(source.fileno())
        require(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= maximum, "invalid file size or type")
        data = source.read(info.st_size + 1)
        require(len(data) == info.st_size, "file size changed")
        return data


def verify(args):
    metadata = captured_file(args.manifest, 4 * 1024**2)
    if args.manifest_sha256 is not None:
        actual_digest = hash_bytes(metadata)
        for pin in args.manifest_sha256:
            require(re.fullmatch(DIGEST, pin), "expected a complete SHA-256 manifest digest")
            require(actual_digest == pin, "manifest digest differs")
    meta = json.loads(metadata, object_pairs_hook=unique)
    expected = positions(meta, args.published)
    pin = meta["archive"]
    data = captured_file(args.archive, pin["bytes"])
    require(len(data) == pin["bytes"] and hash_bytes(data) == pin["sha256"], "archive digest differs")
    if meta["schemaVersion"] == 2:
        integrity = "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode("ascii")
        require(pin["integrity"] == integrity, "archive integrity differs")
    # Bound decompression to regular payload + per-entry header/padding + final tar block.
    bound = sum(r["bytes"] + 1024 for r in expected.values()) + 10240
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as gz:
        expanded = gz.read(bound + 1)
    require(len(expanded) <= bound, "expanded tar exceeds inventory bound")
    members = {}
    with tarfile.open(fileobj=io.BytesIO(expanded), mode="r:") as tar:
        end = 0
        for member in tar:
            require(member.offset == end and member.offset_data == end + tarfile.BLOCKSIZE and
                    expanded[end + 257:end + 265] == tarfile.POSIX_MAGIC, "unexpected USTAR member framing")
            payload_end = member.offset_data + member.size
            end = (payload_end + tarfile.BLOCKSIZE - 1) // tarfile.BLOCKSIZE * tarfile.BLOCKSIZE
            require(not any(expanded[payload_end:end]), "unexpected member padding")
            name = member.name.removeprefix("package/")
            require(member.name == "package/" + name and name in expected and name not in members and
                    member.type == tarfile.REGTYPE and not member.pax_headers and not member.linkname and
                    member.size == expected[name]["bytes"], "unexpected tar member: " + member.name)
            raw = tar.extractfile(member).read()
            require(len(raw) == member.size and hash_bytes(raw) == expected[name]["sha256"], "member digest: " + name)
            if name != BINARY:
                raw.decode("utf-8")
            members[name] = raw
        tail = len(expanded) - end
        require(tar.offset == end and len(expanded) % tarfile.BLOCKSIZE == 0 and
                2 * tarfile.BLOCKSIZE <= tail < 2 * tarfile.BLOCKSIZE + tarfile.RECORDSIZE and
                not any(expanded[end:]), "invalid USTAR end framing")
    require(members.keys() == expected.keys(), "missing archive members")
    package_contract(members["package.json"], meta)
    if args.cache:
        cached = inventory(args.cache)
        require(cached.keys() == expected.keys(), "unexpected cached file set")
        for name, path in cached.items():
            require(path.stat().st_size == expected[name]["bytes"] and
                    hash_bytes(path.read_bytes()) == expected[name]["sha256"], "corrupt cache: " + name)
    target = args.snapshot or args.binary or args.full
    if target:
        require(not target.exists() and not target.is_symlink(), "extraction destination already exists")
        stage = Path(tempfile.mkdtemp(dir=target.parent))
        try:
            names = meta["textSnapshot"] if args.snapshot else ([BINARY] if args.binary else members)
            for name in names:
                path = stage / (Path(name).name if args.binary else name)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(members[name])
            stage.rename(target)
        finally:
            if stage.exists():
                shutil.rmtree(stage)
    if args.pair:
        args.pair.mkdir(mode=0o700)
        (args.pair / pin["name"]).write_bytes(data)
        (args.pair / (pin["name"][:-4] + ".json")).write_bytes(metadata)
    result = dict(schemaVersion=meta["schemaVersion"], channel=meta["channel"], archive=pin,
                verifiedMembers=len(members), source=meta["source"], inventory=meta["inventory"],
                package=json.loads(members["package.json"]), wasmBindgenVersion=meta["wasmBindgenVersion"])
    if args.metadata:
        result["metadata"] = {name: json.loads(raw, object_pairs_hook=unique) for name, raw in members.items()
                              if expected[name]["role"] == "metadata"}
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("pack")
    p.add_argument("root", type=Path)
    p.add_argument("archive", type=Path)
    v = sub.add_parser("verify")
    v.add_argument("manifest", type=Path)
    v.add_argument("archive", type=Path)
    v.add_argument("--cache", type=Path)
    v.add_argument("--metadata", action="store_true")
    v.add_argument("--manifest-sha256", action="append")
    v.add_argument("--published", action="store_true")
    out = v.add_mutually_exclusive_group()
    for option in ("snapshot", "binary", "full", "pair"):
        out.add_argument("--" + option, type=Path)
    args = parser.parse_args()
    print(json.dumps(pack(args.root, args.archive) if args.command == "pack" else verify(args)))
