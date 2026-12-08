# IDMLFlow

IDMLFlow finally lets you export your documents outside InDesign, in **DOCX, ODT and Markdown** formats. It is an engine for converting InDesign documents into structured, reusable documents. It maps their styles to editorial roles: headings, paragraphs, quotations, lists, notes and character styles.

IDMLFlow draws inspiration from the capabilities of Transpect’s [idml2xml](https://github.com/transpect/idml2xml) and [idml2xml-frontend](https://github.com/transpect/idml2xml-frontend), as well as Yann Trividic’s [IDML-to-DocBook converter](https://codeberg.org/outdesign/idml2docbook). These tools serve as references for designing a new Rust engine, built for local applications and the browser.

Its **Rust** core can be used as a native library and compiled to **WebAssembly**. The architecture combines this core with a **TypeScript SDK** to run conversions in a browser Web Worker, without a Python conversion service or a Java/XProc pipeline to deploy.

This repository contains the Rust engine, WASM bindings, TypeScript SDK and native CLI.

## Try the native CLI

From the repository root, generate a small IDML file and inspect it. The CLI writes each document’s results into a separate directory and refuses to overwrite an existing result.

```sh
python3 tests/fixtures/synthetic/package/generate.py basic > basic.idml
node -e "const fs=require('node:fs'); fs.writeFileSync('limits.json', JSON.stringify(require('./src/runtime-calibration.json').cli))"
pnpm cli inspect --input basic.idml --limits limits.json --output-dir inspected
pnpm cli docbook --input basic.idml --limits limits.json --output-dir converted
```

The CLI also accepts a directory or an assembly ZIP. Select the assembly when conversion needs linked files. Selecting an individual IDML grants access only to that file. The `hub`, `styles` and `modify` commands produce Hub XML, style exports and modified IDML respectively. Use `--request` for operation settings.

## Build the SDK

Use Node 24.14.1, pnpm 10.33.0, Python 3.11 or later, rustup and Docker with Buildx. The Rust workspace pins Rust 1.93.1. The WASM builder uses its pinned Linux AMD64 image on every host.

```sh
pnpm install --frozen-lockfile
(cd rust && rustup show active-toolchain && cargo install --locked wasm-bindgen-cli --version 0.2.108)
pnpm build:wasm
pnpm build
pnpm download:pandoc
```

The SDK ships the IDML bindings, Workers and WASM. Hosts supply a separate Pandoc 3.9 WASM for DOCX, ODT and Markdown exports. The downloader verifies the archive and extracted program. To use an existing upstream archive, run `pnpm download:pandoc --archive PATH`. Serve the extracted `assets/pandoc/pandoc.wasm` from an application-controlled URL. Browser conversion runs locally in Workers. Node conversion uses a supervised Pandoc child process.

To convert the sample with the native CLI and built Node helper:

```sh
node -e "require('node:fs').writeFileSync('mapping.json', JSON.stringify({name:'Example',rules:[]}))"
pnpm cli convert --input basic.idml --limits limits.json --mapping mapping.json \
  --format docx --pandoc-wasm assets/pandoc/pandoc.wasm --output-dir word
```

## Use the package

Install a verified SDK tarball with `pnpm add ./idmlflow-sdk-0.1.4.tgz`. A browser host passes selected files, a mapping profile, finite memory budgets and URLs for the two programs. The SDK returns document bytes with a receipt that describes the actual artifact and media dispositions. Check diagnostics and refusals when importing books with unsupported structures or resources. Full conversion parity has not been established.

Version 0.1.4 reports `idmlflow-docbook-v1` in `effectiveOptions.entrypoint` for DocBook conversion. This metadata identifies the option profile. The XML namespace, element names and option defaults retain their format meanings. See the [browser, Node and CLI API guide](docs/api.md).

## Test and package

```sh
node scripts/cargo.mjs test --workspace --exclude idmlflow-cli --locked
pnpm generate:contracts
pnpm lint
pnpm test
pnpm test:tables
pnpm test:delivery
```

After building the SDK and acquiring Pandoc, run `node scripts/cargo.mjs test -p idmlflow-cli --locked` and `pnpm test:node`. The Node writer checks also use the native Pandoc 3.9 executable on PATH. Install Chromium with `pnpm exec playwright install chromium` for `pnpm test:e2e:ci`.

From a clean, committed checkout, create and verify a local SDK pair:

```sh
pnpm package:sdk delivery
pnpm check:delivery delivery/idmlflow-sdk-0.1.4.json delivery/idmlflow-sdk-0.1.4.tgz
```

Choose an output directory on a filesystem that supports hard links. The producer uses hard links to install completed files without overwriting existing ones. After verification, you can copy the ordinary manifest and tarball to another filesystem.

The package command rebuilds with Docker. To reuse the canonical bindings after a build, pass `--verified-wasm wasm` after the output directory. The current compiler-input digest and all four output hashes and lengths must match the committed manifest. Consumers can run `pnpm verify:sdk MANIFEST ARCHIVE --manifest-sha256 DIGEST` with an independently obtained manifest digest. To exercise a fresh tarball and text-snapshot install, build the CLI with `node scripts/cargo.mjs build -p idmlflow-cli --locked`, then run `pnpm test:consumers MANIFEST ARCHIVE REPORT_DIRECTORY` with Chromium and registry access.

The project is licensed under AGPL-3.0-only. The SDK carries component notices and full third-party license texts. See the [license](LICENSE), [component notices](notices/NOTICE.md) and [contribution guide](CONTRIBUTING.md).
