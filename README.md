# IDMLFlow

IDMLFlow finally lets you export your documents outside InDesign, in **DOCX, ODT and Markdown** formats. It is an engine for converting InDesign documents into structured, reusable documents. It maps their styles to editorial roles: headings, paragraphs, quotations, lists, notes and character styles.

IDMLFlow draws inspiration from the capabilities of Transpect’s [idml2xml](https://github.com/transpect/idml2xml) and [idml2xml-frontend](https://github.com/transpect/idml2xml-frontend), as well as Yann Trividic’s [idml2docbook converter](https://codeberg.org/outdesign/idml2docbook). These tools serve as references for designing a new Rust engine, built for local applications and the browser.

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

Version 0.3.0 can convert selected TIFFs to PNG for DOCX, ODT and Markdown. Run `pnpm download:images` to provision the separate pinned codec, or pass `--archive PATH` to use a local upstream archive. Supply the verified bytes through the SDK’s lazy image loader or give the CLI `--image-wasm assets/images/magick.wasm`. See the [image setup, provenance and supported TIFF profile](docs/api.md#optional-tiff-conversion).

To convert the sample with the native CLI and built Node helper:

```sh
node -e "require('node:fs').writeFileSync('mapping.json', JSON.stringify({name:'Example',rules:[]}))"
pnpm cli convert --input basic.idml --limits limits.json --mapping mapping.json \
  --format docx --pandoc-wasm assets/pandoc/pandoc.wasm --output-dir word
```

## Use the package

Install the exact SDK version after it appears on npm.

```sh
npm install --save-exact @spectral_labs/idmlflow@0.6.2
```

To install from an archive, download the published pair from [GitHub Releases](https://github.com/labs-Spectral/idmlflow-core/releases) and obtain the final manifest SHA-256 from an independent release record. Verify the pair with `scripts/verify-sdk.mjs` from an IDMLFlow checkout that supports the selected version.

```sh
gh release download idmlflow-v0.6.2 --repo labs-Spectral/idmlflow-core \
  --pattern idmlflow-sdk-0.6.2.json --pattern idmlflow-sdk-0.6.2.tgz --dir ./idmlflow-release
node "$IDMLFLOW_SOURCE/scripts/verify-sdk.mjs" \
  ./idmlflow-release/idmlflow-sdk-0.6.2.json ./idmlflow-release/idmlflow-sdk-0.6.2.tgz \
  --published --manifest-sha256 "$IDMLFLOW_MANIFEST_SHA256"
npm install --save-exact ./idmlflow-release/idmlflow-sdk-0.6.2.tgz
```

A browser host passes selected files, a mapping profile, finite memory budgets and asset locations. The SDK returns document bytes with a receipt that describes the actual artifact and media dispositions. Check diagnostics and refusals when importing books with unsupported structures or resources.

### Markdown in 0.6.2

The Markdown writer omits empty paragraphs, including empty styled blocks and captions, for individual documents and composed books. Figures, image identifiers, notes and anchors are preserved.

### Linked PSD and TIFF color modes in 0.6.1

Convert saved composites of linked RGB and grayscale 8-bit PSDs, 1-bit Bitmap PSDs, and ICC-profiled opaque CMYK 8-bit PSDs and TIFFs to PNG for an individual document or an ordered book. Set `target.imageConversion` to `psd-to-png-v1` for PSD or `tiff-and-psd-to-png-v1` to enable both recipes. DOCX and ODT embed the PNG. Markdown returns it as a sidecar. [Supported PSDs and app update instructions](docs/api.md#optional-psd-conversion)

### Ordered chapters in 0.5.0

Supply caller-selected chapters in reading order to produce one DOCX, ODT or Markdown document. Check the order, mapping, resources and reference settings with `checkComposition`, then pass its binding to `compose`. The receipt records each chapter occurrence and its source image placements. For each exported image, it identifies the verified asset bytes and output locations. [Browser and low-level composition examples](docs/api.md#ordered-composition)

### Markdown media in 0.4.0

Pass `{ markdownMediaDirectory: 'media' }` to `runtime.convert` or `projectDocument` to place linked Markdown images under `media/`. Save the document under your chosen name and write each entry of `result.files` at its literal relative path. A chapter without linked images produces just the Markdown document. [Browser and per-chapter examples](docs/api.md#markdown-media-directory)

Update the SDK, its bundled Workers and any separately hosted IDML WASM to the same version. The external assets remain Pandoc 3.9 and `@imagemagick/magick-wasm@0.0.46`.

### Upgrading to 0.2.0

DOCX exports preserve native footnote references and authored note paragraphs, including tabs and inline formatting. The SDK gives five mapped styles readable primary names in Word. The default `first-paragraph` role shares the stock `FirstParagraph` style with automatic first paragraphs, so callers inspecting the generated style ID should expect `FirstParagraph` in place of `IDML-P-first-paragraph`. See the [DOCX style rules and defaults](docs/api.md#word-style-names) for reference binding and ambiguity handling.

Use the DOCX-only `wordStyleNames` option to set a primary name for a mapped role tuple. For example, a publisher can bind the `epigraph` role to its reference document's `PressQuote` style and retain the template formatting.

```js
const artifact = await runtime.convert(files, mapping, { format: 'docx' }, {
  referenceDoc: { filename: 'Press.docx', bytes: referenceBytes },
  wordStyleNames: [{ family: 'paragraph', roles: ['epigraph'], name: 'Opening Quotation', referenceStyleId: 'PressQuote' }],
})
```

DocBook conversion reports `idmlflow-docbook-v1` in `effectiveOptions.entrypoint`. This metadata identifies the option profile. The XML namespace, element names and option defaults retain their format meanings. See the [browser, Node and CLI API guide](docs/api.md).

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
pnpm check:delivery delivery/idmlflow-sdk-0.6.2.json delivery/idmlflow-sdk-0.6.2.tgz
```

Choose an output directory on a filesystem that supports hard links. The producer uses hard links to install completed files without overwriting existing ones. After verification, you can copy the ordinary manifest and tarball to another filesystem.

The package command rebuilds with Docker. To reuse the canonical bindings after a build, pass `--verified-wasm wasm` after the output directory. The current compiler-input digest and all four output hashes and lengths must match the committed manifest. Consumers can run `pnpm verify:sdk MANIFEST ARCHIVE --manifest-sha256 DIGEST` with an independently obtained manifest digest. To exercise a fresh tarball and text-snapshot install, provision both external WASM assets with `pnpm download:pandoc` and `pnpm download:images`. Build the CLI with `node scripts/cargo.mjs build -p idmlflow-cli --locked`, then run `pnpm test:consumers MANIFEST ARCHIVE REPORT_DIRECTORY` with Chromium and registry access.

## Release the SDK

Maintainers release the exact manifest and tarball from full CI on protected `main`. A full manual CI run on the same commit also qualifies. CI retains `verified-sdk-<attempt>` for 14 days. Use the [CI runs](https://github.com/labs-Spectral/idmlflow-core/actions/workflows/ci.yml) to select the successful run ID and attempt. From a clean checkout of the exact release commit, inspect and verify this pair before authorizing the tag.

```sh
export CI_RUN_ID='SUCCESSFUL_RUN_ID'
export CI_RUN_ATTEMPT='SUCCESSFUL_ATTEMPT_NUMBER'
export SDK_OUTPUT=/absolute/path/to/empty/release-output
SDK_VERSION=$(node -p 'require("./package.json").version')
SDK_TAG="idmlflow-v$SDK_VERSION"
gh run download "$CI_RUN_ID" --repo labs-Spectral/idmlflow-core \
  --name "verified-sdk-$CI_RUN_ATTEMPT" --dir "$SDK_OUTPUT"
node scripts/check-delivery.mjs "$SDK_OUTPUT/idmlflow-sdk-$SDK_VERSION.json" "$SDK_OUTPUT/idmlflow-sdk-$SDK_VERSION.tgz"
```

### Publish and recover

Before tagging, confirm the npm trusted publisher points to `labs-Spectral/idmlflow-core` and `publish.yml` with the environment field empty and permission for both npm publish and npm dist-tag. Leave `IDMLFLOW_OWNER_BOOTSTRAP_VERSION` unset for OIDC releases. [npm trusted publishing settings](https://docs.npmjs.com/trusted-publishers/)

Push a new tag from the exact clean commit qualified by CI. The workflow checks the remote tag against protected main history before publishing.

```sh
git tag "$SDK_TAG" "$(git rev-parse HEAD)"
git push origin "refs/tags/$SDK_TAG"
```

Publishing with `--tag staging` makes the npm version immediately public and permanently uses that package/version. The workflow verifies the registry's exact bytes and GitHub provenance, uploads the same archive, final manifest, and `SHA256SUMS` to a GitHub release, and promotes `latest` after verifying the mirror. Use the [Publish SDK runs](https://github.com/labs-Spectral/idmlflow-core/actions/workflows/publish.yml) to get the release run ID. Keep the journal and final manifest digest in the independent release record.

For a partial failure, download the original run's `release-evidence-<attempt>` and inspect the public npm version, the mirror's draft state and the observed dist-tags. Once the recorded interruption is resolved, rerun all jobs of that original tag workflow. If the qualified artifact expired, rerun all jobs of the original CI run on the identical commit first. Compare the candidate manifest and archive digests with the original release journal and any public bytes before continuing.

```sh
gh run download "$RELEASE_RUN_ID" --repo labs-Spectral/idmlflow-core \
  --name "release-evidence-$RELEASE_RUN_ATTEMPT" --dir "$EVIDENCE_OUTPUT"
gh run rerun "$CI_RUN_ID" --repo labs-Spectral/idmlflow-core # only if CI evidence has expired
gh run watch "$CI_RUN_ID" --repo labs-Spectral/idmlflow-core --exit-status
gh run rerun "$RELEASE_RUN_ID" --repo labs-Spectral/idmlflow-core
gh run watch "$RELEASE_RUN_ID" --repo labs-Spectral/idmlflow-core --exit-status
```

An expired CI run that GitHub can no longer rerun requires a new qualified artifact from the same protected main source before recovery can continue. Keep the tag and archived bytes fixed. If `latest` already references a newer version, the release journal records the conflict while preserving the verified public version and mirror.

### Clear an empty GitHub upload placeholder

An HTTP 502 during an asset upload can leave an empty GitHub asset in the `starter` state. The publisher records the draft ID, asset ID and expected filename, then stops. After the run has stopped, use those values to inspect the original draft and its assets. Confirm that the release tag matches the original run and `draft` is `true`. In that draft's assets, locate the reported ID with the exact filename, `size` equal to `0` and `state` equal to `starter`. [GitHub's upload and cleanup guidance](https://docs.github.com/en/rest/releases/assets#upload-a-release-asset)

```sh
RELEASE_API=repos/labs-Spectral/idmlflow-core/releases
gh api "$RELEASE_API/$RELEASE_ID" --jq '{id,tag_name,draft}'
gh api "$RELEASE_API/$RELEASE_ID/assets?per_page=100" --paginate --jq '.[] | {id,name,size,state}'
gh api "$RELEASE_API/assets/$ASSET_ID" --jq '{id,name,size,state}'
```

A maintainer with release write access may delete just that confirmed placeholder. Preserve all uploaded assets. Then rerun the original tag workflow after any required CI artifact recovery.

```sh
gh api --method DELETE "$RELEASE_API/assets/$ASSET_ID"
gh run rerun "$RELEASE_RUN_ID" --repo labs-Spectral/idmlflow-core
gh run watch "$RELEASE_RUN_ID" --repo labs-Spectral/idmlflow-core --exit-status
```

The project is licensed under AGPL-3.0-only. The SDK carries component notices and full third-party license texts. See the [license](LICENSE), [component notices](notices/NOTICE.md) and [contribution guide](CONTRIBUTING.md).
