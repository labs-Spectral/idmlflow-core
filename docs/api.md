# Using IDMLFlow

Install the exact npm version with `npm install --save-exact @spectral_labs/idmlflow@0.6.2` once it is public. A verified tarball is also supported. See the [package installation instructions](../README.md#use-the-package).

## Low-level IDML WASM

To initialize the Rust engine directly, import the binding and the matching asset URL. A browser host can pass the bundled URL or serve the verified asset at its own URL.

```ts
import init from '@spectral_labs/idmlflow/wasm'
import { defaultIdmlWasmUrl } from '@spectral_labs/idmlflow/wasm-url'

await init({ module_or_path: defaultIdmlWasmUrl })
```

In Node, read the installed asset and pass its bytes explicitly.

```js
import { readFile } from 'node:fs/promises'
import init from '@spectral_labs/idmlflow/wasm'
import { defaultIdmlWasmUrl } from '@spectral_labs/idmlflow/wasm-url'

await init({ module_or_path: await readFile(defaultIdmlWasmUrl) })
```

The IDML WASM provides engine operations. For DOCX, ODT and Markdown projection, the application host supplies the separately verified Pandoc 3.9 program used by its browser loader, Node port or CLI.

## Browser conversion

The package exports ESM modules. Bundle browser code with support for module Workers and module-relative asset URLs. Pass the user’s selected directory entries as `{relativePath, file}` pairs to preserve the names used by linked resources. The example converts one selected IDML with an optional set of linked files.

```ts
import { createBrowserRuntime, runtimeProfiles } from '@spectral_labs/idmlflow'
import { defaultIdmlWasmUrl } from '@spectral_labs/idmlflow/wasm-url'
import type { AssemblyFile, BrowserRuntimeConfig } from '@spectral_labs/idmlflow'
import type { MappingProfile } from '@spectral_labs/idmlflow/contracts'

export async function convert(
  files: AssemblyFile[],
  signal: AbortSignal,
  loadPandocWasm: BrowserRuntimeConfig['loadPandocWasm'],
) {
  const runtime = createBrowserRuntime({
    hostPolicy: runtimeProfiles.browser,
    limits: runtimeProfiles.cli.engine,
    budget: runtimeProfiles.cli.pandoc,
    wasmAssetUrl: defaultIdmlWasmUrl,
    loadPandocWasm,
  })
  try {
    const mapping: MappingProfile = {
      name: 'Body',
      rules: [{ source: { category: 'paragraph', name: 'Body' },
                target: { kind: 'Para' } }],
    }
    return await runtime.convert(files, mapping, { format: 'docx' }, { signal })
  } finally {
    await runtime.dispose()
  }
}
```

The host supplies `loadPandocWasm`. For the pinned Pandoc 3.9 asset, preallocate one 58,379,729-byte buffer and read the decoded bytes into it. Reject a chunk that would exceed the buffer before copying it, and reject early EOF. Return the filled buffer only after EOF confirms the exact length. Honor the supplied abort signal throughout acquisition and cancel any pending read on abort or error.

`createBrowserRuntime` accepts the host’s IDML heap, Pandoc heap and shared byte ceilings in `hostPolicy`. The engine limits separately bound input packages, expanded XML, cached media and artifact bytes. Writer budgets bound AST depth, nodes, resources and output size. Choose limits that fit the client. Each runtime supports one active conversion. Dispose it to release the Workers and outstanding reservations. An aborted or refused conversion rejects its promise.

`createQualifiedBrowserRuntime` accepts `profile: runtimeProfiles.browser` in place of `hostPolicy` and checks the exact shipped asset and measured profile. The reference profile applies to the measured reference-document journey. File size, media and document structure can change the memory required.

## Ordered composition

The 0.5.0 SDK accepts an ordered, nonempty array of occurrences and writes a single DOCX, ODT or Markdown document. Each occurrence has a unique ID, a source and a mapping. To repeat a chapter, supply the same source with another ID. The array determines reading order. `order.source` and `modifiedByUser` record how the caller chose it. Common Office title and language are optional. The Markdown fragment writer refuses those metadata options.

**Browser.** The example accepts a selection containing two loose IDML files and their resources. The caller has moved West ahead of East. A required correction returns its occurrence ID, source part and diagnostic when available.

```ts
import {
  createBrowserRuntime, type AssemblyFile, type BrowserRuntimeConfig,
  type CompositionRequest,
} from '@spectral_labs/idmlflow'
import type { MappingProfile } from '@spectral_labs/idmlflow/contracts'

export async function exportSelection(
  config: BrowserRuntimeConfig, files: AssemblyFile[], mapping: MappingProfile,
  save: (relativePath: string, bytes: Uint8Array) => Promise<void>,
  signal?: AbortSignal,
) {
  const runtime = createBrowserRuntime(config)
  try {
    const request: CompositionRequest = {
      occurrences: ['West', 'East'].map(id => ({
        id, mapping, source: { files, document: { relativePath: id + '/Survey.idml' } },
      })),
      order: { source: 'manual', modifiedByUser: true },
      referencePolicy: 'keep-text',
      target: { format: 'markdown', markdownMediaDirectory: 'media' },
    }
    const review = await runtime.checkComposition(request, { signal })
    if (!review.exportable) return review
    const result = await runtime.compose(request, { expectedBinding: review.binding, signal })
    await save('Surveys.md', result.bytes)
    for (const [relativePath, bytes] of Object.entries(result.files)) {
      await save(relativePath, bytes)
    }
    return result.receipt
  } finally {
    await runtime.dispose()
  }
}
```

Write sidecars under their literal keys, creating parent directories as needed. The optional directory produces `media/r-<sha256>.<extension>`. The default is flat. A book with no linked images returns an empty `files` object. For Office formats, persist the returned document bytes.

**Low-level API.** An integrator supplying one independently authoritative selection per chapter can opt into chapter scope. In this example the plugin has already chosen the order and isolated each chapter’s IDML and linked resources. The host owns its client, writer, image port and any previously collected `AssemblySource`. Keep them alive through both operations and dispose them when the session ends.

```ts
import {
  checkComposition, composeDocument, type AssemblyFile, type ComposeOptions,
  type CompositionRequest, type IdmlClient, type PandocAstPort,
} from '@spectral_labs/idmlflow'
import type { MappingProfile } from '@spectral_labs/idmlflow/contracts'

export async function exportChapters(
  client: IdmlClient, writer: PandocAstPort, options: ComposeOptions,
  chapters: readonly { id: string; files: AssemblyFile[]; mapping: MappingProfile }[],
  referenceDoc: { filename: string; bytes: Uint8Array<ArrayBuffer> },
) {
  const request: CompositionRequest = {
    occurrences: chapters.map(({ id, files, mapping }) => ({
      id, mapping, source: { files }, scope: 'chapter',
    })),
    order: { source: 'plugin', modifiedByUser: false },
    referencePolicy: 'strict',
    target: { format: 'docx', referenceDoc },
  }
  const review = await checkComposition(client, request, writer, options)
  if (!review.exportable) return review
  return composeDocument(client, request, writer, { ...options, expectedBinding: review.binding })
}
```

The browser methods return `Promise<CompositionEligibility>` and `Promise<ComposedArtifact>`. Their optional second arguments are `{ signal?: AbortSignal }` and `{ expectedBinding?: string; signal?: AbortSignal }`, respectively. The root functions take `(client: IdmlClient, request: CompositionRequest, port: PandocAstPort, options: ComposeOptions)` and return the corresponding promises. All four result and request types are exported from the package root. Supply a finite writer `budget` in low-level options and an image port for TIFF or PSD conversion. The browser uses its configured writer and image Workers.

**Resource scope.** A selection without a selector must contain one IDML. For several documents, select an exact `{ resourceId }` or a normalized `{ relativePath, archivePath? }`. Use both the archive and member path for a ZIP member. An occurrence may also use an `AssemblyDocument` directly. Shared scope, the default, requires the placement to identify its media by path. A basename alone can select a resource in chapter scope only when the chapter’s manifest establishes that authority and the match is unambiguous. An unavailable placement yields a visible placeholder when supported. Caller-supplied `provenance` is a string record carried in the receipt.

**Review and limits.** Checks can read the files, project every chapter, qualify math, convert images and inspect a reference document. A successful check has `exportable: true` and an opaque binding. Under `keep-text`, unresolved, excluded, mapping-removed, nonportable and source-document links retain their visible labels with warnings. Page destinations, labels derived from source pagination, and empty links have their own diagnostics. Under `strict` those eight issue codes require correction. Other native or writer blockers still prevent export. Each issue has a kind and an occurrence ID, or `null` for shared settings. Counts include warnings, corrections, blockers, information and totals by diagnostic code. A refused check has `binding: null`.

Compose repeats qualification against current inputs and rejects a stale binding before final export. It can reject at final writer execution or package verification. Supply an `AbortSignal` for either operation. A browser runtime serializes checks, compositions and single-document conversions. `cost` reports prepared occurrences, source bytes, bytes returned by resource reads and elapsed time. The chapter-level `occurrenceBudget` can tighten the writer budget. `compositionLimits` independently bounds `maxOccurrences`, `maxSelectionBytes`, `maxSourceBytes` and `maxResourceReadBytes`. Repeated selections, sources and reads count again. Each byte ceiling defaults to the writer's input ceiling, and the occurrence ceiling defaults to the smaller of 1,024 and the writer node ceiling.

**Office references.** Supply one common reference matching the target format. ODT named roles require their definitions in that reference. DOCX can bind role tuples through `wordStyleNames`. Composition checks externally linked or opaque Office content and note numbering in the reference and final document. Footnotes must run continuously from one. Source pagination has no meaning in the composed document. Raw pass-through content requires a different export contract.

**Output evidence.** The version 1 composition receipt records the order, source and mapping fingerprints, observed resource reads, note and list evidence and per-occurrence media placements. A placement’s `assetKey` points to its verified content and locations in `receipt.assets`. Final artifact and sidecar fingerprints cover the bytes returned to the caller.

**Measured browser case.** Twelve illustrated chapters totaling 83,258 IDML bytes produced a 1.79 MB DOCX with 49 placed images, 11 placeholders, 12 footnotes and 24 independent lists. Check and compose took 1.27 s and 0.88 s in Chromium 147, and 2.25 s and 1.21 s in WebKit 26.4. The run used a 16,000,000-byte input limit, a 12,000,000-byte output limit, 32 file slots, 100,000 nodes and depth 100. Peak logical reservation was 926,881,417 bytes. Sampled linear heaps reached 4,128,768 bytes for IDML, 113,639,424 for Pandoc and 16,777,216 for images. All three Workers retired with zero SDK-owned bytes after disposal. Times cover the local SDK operations on this sample. Host staging, persistence and end-to-end deadlines require measurement in the integrating application.

Update the SDK, its module Workers, Rust bindings and IDML WASM together. If the app serves assets itself, deploy the copies identified by the SDK manifests in `dist/wasm`, `dist/pandoc` and `dist/images`. The external programs are Pandoc 3.9 and ImageMagick WASM 0.0.46. A browser runtime configured for TIFF or PSD also needs its matching image Worker and verified codec asset.

For an individual conversion, pass `referencePolicy` in the fourth argument to `runtime.convert` to opt in to the hyperlink policy. Low-level callers select it at mapping time with `client.applyMappingWith(editorial, { profile, references: 'keep-text' })`. The existing `applyMapping` operation and the default single-document conversion retain their historical behavior.

## Optional TIFF conversion

Supply `loadImageMagickWasm` when creating a browser runtime to enable the `tiff-to-png-v1` recipe for eligible selected TIFFs in DOCX, ODT and Markdown. A runtime configured with an image loader starts the image Worker and requests the WASM on the first eligible TIFF. Ordinary PNG and JPEG, missing TIFFs and pruned placements leave that path idle. For explicit selection, set `imageConversion: 'tiff-to-png-v1'` on the projection target and provide a runtime loader or an image port. The native CLI enables the recipe when given `--image-wasm`.

The `@spectral_labs/idmlflow/images` export contains `imageMagickAsset`, `imageConversionDefaults`, `createBrowserImageConversionPort` and SDK-owned port types. The full package and verified text snapshot carry the browser and Node image Workers plus `dist/images/asset-manifest.json`, `dist/images/upstream/LICENSE`, `dist/images/upstream/NOTICE` and the source and build references in `dist/images/upstream/README.md`. The host provisions ImageMagick WASM separately. The archive bundles only the IDML WASM, and the npm runtime dependency list stays the same.

Use `pnpm download:images --output PATH` from a source checkout, with `--archive PATH` for a local upstream archive. The helper checks the registry archive and extracts its portable wasm32 build. The runtime checks the original 15,488,888-byte WASM with SHA-256 `9d4d47d8cce4317c8dd2c05a57d896d71d99af454ac5d2ab51b43058cee417ae` before bounding its linear memory. The recipe uses `@imagemagick/magick-wasm@0.0.46` and ImageMagick 7.1.2-35 Q8 wasm32. Consult the full native notice and source references when redistributing the external asset. [Pinned asset manifest](https://github.com/labs-Spectral/idmlflow-core/blob/idmlflow-v0.3.0/src/images/asset-manifest.json) · [Upstream notices and provenance](https://github.com/labs-Spectral/idmlflow-core/blob/idmlflow-v0.3.0/src/images/upstream/README.md)

For a hosted browser or offline desktop build, ship the module Worker files with the application and serve the independently verified WASM at app-controlled URLs. Pass an abort-aware loader that reads exactly `imageMagickAsset.wasm.bytes` into a buffer and rejects oversized responses or early EOF. A Tauri host can include the WASM as a packaged resource and expose it through its local asset transport, or read it via a capability granted to the application. Keep the module Workers same-origin. Local WebKit and Chromium journeys have been exercised with self-hosted module Workers and `script-src 'self' 'wasm-unsafe-eval'`. Tauri packaging, its custom origin and individual app integration require verification in the target application.

The default profile allows up to 64 MiB each for input and output, 25 million pixels, 4 MiB of ICC data, a 256 MiB image WASM linear-memory ceiling and 30 seconds per conversion. Host ownership and writer budgets apply separately. The recipe handles the supported single-page grayscale, RGB and indexed TIFF cases up to 8 bits per sample, plus 8-bit process CMYK TIFF with a usable embedded CMYK profile and four opaque ink channels. It applies orientation to pixels and retains resolution. Gray and RGB keep supported ICC bytes. The CMYK conversion emits sRGB with an embedded destination profile. These limits describe the qualified codec profile. Process memory and general TIFF fidelity vary with inputs and hosts.

DOCX and ODT use the derivative in the document package, and Markdown returns it as a sidecar. Read the receipt’s `media` entries for the original placement, identity, disposition and output locations. Each derivative records the original TIFF digest and length, exact PNG digest and length, dimensions, recipe, converter version and codec asset digest. Compare the derivative’s output digest with the embedded file or sidecar. Use the artifact digest for the main document. Preserve the original TIFF if it is needed for archival use.

The native engine binds each supplied derivative to its live preparation. It validates the PNG structure, checks the oriented dimensions and the expected source or sRGB destination profile, and computes the digest of the supplied PNG bytes. The first-party image adapter verifies and executes the pinned codec. When you inject a custom image port or call `supplyImageDerivative` directly, the supplying host vouches for the converter identity and for how the output pixels were produced.

## Optional PSD conversion

Use `imageConversion: 'psd-to-png-v1'` to select PSD conversion, or `imageConversion: 'tiff-and-psd-to-png-v1'` to enable both recipes in one request. Existing targets using `tiff-to-png-v1` and callers that provide a codec without selecting a policy still convert TIFF only. Provide the same `loadImageMagickWasm` loader used for TIFF, or pass an image conversion port to the low-level SDK.

The PSD recipe reads the saved composite at the original pixel dimensions. Use **Maximize Compatibility** in Photoshop to include a usable composite. The recipe accepts raw, PackBits and ZIP storage. ZIP prediction is supported for admitted 8-bit modes. For an InDesign placement with an explicit layer visibility override, the output uses the saved composite and reports `psd_layer_visibility_override`. Check the placement against InDesign when its appearance matters. [Adobe layer comp documentation](https://helpx.adobe.com/photoshop/desktop/app-integrations/use-photoshop-layer-comps-in-indesign.html)

### Linked image support in 0.6.1

| Source mode | PSD | TIFF | ICC and alpha |
| --- | --- | --- | --- |
| RGB | 8-bit composite | Supported RGB 8-bit | Compatible RGB ICC is preserved when embedded. Qualified transparency paths remain available. |
| Grayscale | 8-bit composite | Supported 8-bit grayscale | Compatible Gray ICC is preserved. Photoshop merged alpha and BlackIsZero TIFF gray alpha are qualified. WhiteIsZero TIFF with alpha remains outside qualification. |
| Bitmap | 1-bit black and white, packed rows | 1-bit BlackIsZero and WhiteIsZero | PSD output uses an 8-bit grayscale PNG with exact black and white pixels. Both qualified TIFF polarities are opaque. |
| Indexed | Outside qualification | Supported palettes whose values fit the PNG representation | TIFF palette ICC remains outside qualification. |
| CMYK | 8-bit opaque composite with embedded CMYK ICC | 8-bit opaque, four process inks with embedded CMYK ICC | Converts to 8-bit PNG with a fixed sRGB ICC, relative colorimetric intent and black point compensation. The derivative receipt records `cmyk-to-srgb-v1`. A missing profile yields a localized placeholder. |
| Duotone or named inks | Photoshop Duotone yields a localized placeholder | Named TIFF separations yield a localized placeholder | Photoshop’s two-ink reference differed from the grayscale samples by up to ΔE76 28.00. The SDK omits the grayscale approximation. The TIFF named-ink witness was refused by Photoshop, so the ink rendering remains unqualified. |

16-bit data, PSD Lab, PSD Multichannel and PSB are outside this release’s qualified profile. CMYK with alpha requires separate qualification. The PSD compatibility check distinguishes unsupported mode and depth. [Photoshop file formats specification](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/) · [TIFF 6.0 separations](https://pdfa.org/wp-content/uploads/2020/07/TIFF6.pdf#page=70)

The Photoshop CMYK oracle uses relative colorimetric intent, black point compensation and disabled dithering. The tolerance is ΔE76 ≤ 1.0 for each pixel in CIELAB calculated from sRGB with D65. Opacity and dimensions must match exactly. The grayscale and Bitmap sample comparisons use exact opacity, dimensions and opaque pixels. The test allows one sample of rounding for partially transparent grayscale PSD pixels.

The PSD defaults allow 64 MiB of input, 64 MiB of PNG output, 25 million pixels, 64 source layers, 4 MiB of ICC data, 256 MiB of ImageMagick WASM linear memory and 30 seconds per conversion. The image port can apply a lower `maxPsdLayers` or other host limits. Writer, resource and runtime budgets also apply. Limits are ceilings and individual images may reach the available memory or deadline sooner. Each successful PSD conversion has the individual `psd-to-png-v1` derivative recipe in the receipt. The recipe ignores auxiliary saved selection channels when preparing the composite for the decoder.

Read the media receipt and diagnostics before reporting a successful conversion of a placement. `psd_composite_missing` identifies an absent composite. `psd_invalid_data` identifies malformed structure and `psd_composite_unreadable` identifies a decode failure after admission. `psd_unsupported_mode`, `psd_unsupported_depth` and `psd_unsupported_profile` identify cases outside the supported PSD mode, depth or container profile. `psd_invalid_icc_profile` and `tiff_invalid_icc_profile` identify invalid or unusable embedded profiles. `psd_icc_profile_required` and `tiff_missing_icc_profile` identify untagged CMYK. TIFF also distinguishes `tiff_unsupported_mode`, `tiff_unsupported_depth`, `tiff_named_inks_unsupported` and `tiff_budget_exceeded`. `psd_limit_exceeded` and `psd_conversion_timeout` identify media budget and codec deadline failures. The output keeps a visible placeholder for each refused placement. Caller cancellation cancels the export, and a failure to load or verify the pinned codec is an export error.

For a single IDML, or for each chapter when writing a separate document, use the same target. The runtime below is configured with `loadImageMagickWasm`.

```ts
const result = await runtime.convert(
  files,
  mapping,
  { format: 'markdown', imageConversion: 'tiff-and-psd-to-png-v1' },
  { markdownMediaDirectory: 'media', signal },
)
```

A book uses the policy on its composition target. Run both operations with the same request, and rerun the check if the target, including the image policy, changes.

```ts
import type { CompositionRequest } from '@spectral_labs/idmlflow'

const request: CompositionRequest = {
  occurrences,
  order: { source: 'manual', modifiedByUser: false },
  referencePolicy: 'keep-text',
  target: {
    format: 'markdown',
    markdownMediaDirectory: 'media',
    imageConversion: 'tiff-and-psd-to-png-v1',
  },
}

const review = await runtime.checkComposition(request, { signal })
const artifact = review.exportable
  ? await runtime.compose(request, { expectedBinding: review.binding, signal })
  : undefined
```

For DOCX or ODT, select that format, omit `markdownMediaDirectory` and save the returned document bytes. Its PNGs are incorporated in the document package. For Markdown, save the document and write every `result.files` or `artifact.files` entry at its literal relative path. Compare the paths, media dispositions and digests with the receipt. The native CLI accepts the same image policy in its `--target` JSON with `--image-wasm` and continues to use flat Markdown sidecars.

### App deployment

Install the exact SDK when the [0.6.2 release](https://github.com/labs-Spectral/idmlflow-core/releases/tag/idmlflow-v0.6.2) is available.

```sh
npm install --save-exact @spectral_labs/idmlflow@0.6.2
```

- Deploy the SDK, its bundled Workers, the IDML WASM and its glue from the same 0.6.2 release. For a text snapshot or independently served files, use the verified release manifest to check the copies in `dist/worker`, `dist/pandoc`, `dist/images` and the matching IDML WASM. Give each deployed SDK version its own asset URLs when older builds may still be open.
- Keep the existing verified Pandoc 3.9 and `@imagemagick/magick-wasm@0.0.46` WASM files. Supply the ImageMagick asset through the existing abort-aware loader.
- Use the same image conversion policy as in 0.6.1. If your target still uses TIFF only, replace `target.imageConversion: 'tiff-to-png-v1'` with `target.imageConversion: 'tiff-and-psd-to-png-v1'` for individual exports, separate chapter exports, and the grouped book request wherever both formats are wanted. For a grouped book, pass the binding from `checkComposition` to `compose` with the same target. A policy change requires a new eligibility check.
- Verify a linked grayscale PSD such as Figure 1.1 and an ordered book with PSD and TIFF in the packaged app. Check localized warnings and the media receipt. For Markdown with `media/`, persist each file at the exact path returned by the SDK and compare its digest with the receipt. The native INDB reader already used by Desktop has its own delivery.

## Editorial output

Pass a semantic mapping from source paragraph or character styles to editorial roles. Supply `referenceDoc: {filename, bytes}` for a reference DOCX or ODT. The returned `bytes`, `files` and `receipt` describe the main output, sidecars and observed media handling. Markdown links sidecars. DOCX and ODT can embed supported media. Callers should inspect each media disposition before reporting a complete export. Named styles for ODT must exist in the supplied reference.

DOCX places the native footnote marker in the first authored paragraph, including paragraphs wrapped by a role or identifier. The writer keeps later paragraphs and source tabs. Note paragraphs use Word’s Footnote Text unless their role matches a paragraph style in the supplied reference. That style retains its ID, formatting and links to other styles. Body paragraphs can use the same role independently. A note starting with an empty paragraph or structural block produces a writer diagnostic.

### Markdown media directory

Pass `markdownMediaDirectory: 'media'` for Markdown links such as `media/r-….png`. The default puts sidecars beside the Markdown file. Both layouts use the same generated basenames. The main document name and outer directory belong to the caller. Write the returned Markdown bytes and use each `result.files` key literally as a relative path. The receipt records these paths in `media[].filename`, `location` and `locations`. Placeholders have no file. DOCX and ODT keep their embedded media. The native CLI continues to write flat Markdown sidecars.

This browser example takes a configured runtime, selected assembly files, a mapping and a caller-selected directory handle. Use a fresh output directory and a valid document filename for each document. The helper creates subdirectories only when a returned file needs them and returns the receipt after the writes finish.

For portability, the helper compares planned file and directory paths with ASCII letters folded to lowercase. It rejects conflicts before creating any directory or writing any file and preserves the literal spelling of accepted paths. An application that needs to preserve case-distinct names can supply its own adapter for a case-sensitive destination. Each write commits independently. The application coordinates concurrent exports and handles recovery from write failures across documents.

```js
async function writeMarkdown(directory, documentName, result) {
  const plan = [
    { parts: [documentName], bytes: result.bytes },
    ...Object.entries(result.files).map(([path, bytes]) => ({ parts: path.split('/'), bytes })),
  ]
  const seen = new Map()
  for (const { parts } of plan) {
    const path = parts.join('/')
    for (let i = 0; i < parts.length; i++) {
      const prefix = parts.slice(0, i + 1).join('/')
      const folded = prefix.replace(/[A-Z]/g, letter => letter.toLowerCase())
      const isFile = i === parts.length - 1
      const prior = seen.get(folded)
      if (prior && (prior.prefix !== prefix || prior.isFile || isFile)) {
        throw new Error(`Output paths "${prior.path}" and "${path}" conflict`)
      }
      seen.set(folded, { prefix, isFile, path })
    }
  }

  async function write(parent, name, bytes) {
    const file = await parent.getFileHandle(name, { create: true })
    const stream = await file.createWritable()
    await stream.write(bytes)
    await stream.close()
  }
  for (const { parts, bytes } of plan) {
    let parent = directory
    for (const part of parts.slice(0, -1)) {
      parent = await parent.getDirectoryHandle(part, { create: true })
    }
    await write(parent, parts[parts.length - 1], bytes)
  }
  return result.receipt
}

export async function exportMarkdown(runtime, files, mapping, directory) {
  const result = await runtime.convert(files, mapping, { format: 'markdown' }, {
    markdownMediaDirectory: 'media',
  })
  return writeMarkdown(directory, 'Document.md', result)
}
```

For a book, reuse your client and Pandoc port. Pass each chapter's mapped handle, resource host, output directory and document name. With the same `writeMarkdown` helper, each call writes just that chapter's files and returns its own receipt.

```js
import { projectDocument } from '@spectral_labs/idmlflow'

export async function exportChapters(client, port, budget, chapters) {
  const receipts = []
  for (const { mapped, resourceHost, directory, documentName } of chapters) {
    const result = await projectDocument(client, mapped, { format: 'markdown' },
      port, resourceHost, { budget, markdownMediaDirectory: 'media' })
    receipts.push(await writeMarkdown(directory, documentName, result))
  }
  return receipts
}
```

Use the same version of the SDK, Workers and IDML WASM when upgrading a full install, hydrated text snapshot or custom WASM URL. Pandoc 3.9 and the optional ImageMagick 0.0.46 WASM package retain their existing pins.

### Word style names

Both `projectDocument` and browser `runtime.convert` accept `wordStyleNames?: readonly WordStyleName[]` for DOCX. The SDK exports the entry type at the package root. Each entry supplies a `family` of `paragraph` or `character`, a nonempty ordered `roles` array, a primary `name`, and an optional exact `referenceStyleId`. Applications can save the returned bytes directly. The same mapping schema and role identifiers serve all output formats.

| Family | Role | Default primary name in Word |
| --- | --- | --- |
| Paragraph | `first-paragraph` | First Paragraph |
| Paragraph | `epigraph` | Epigraph |
| Paragraph | `figure-caption` | Figure Caption |
| Paragraph | `ordered-list-abc` | Ordered List ABC |
| Character | `largecaps` | Large Capitals |

An entry overrides exactly one family and case-sensitive ordered tuple. Other tuples use their technical `IDML-P-` or `IDML-C-` name. Inactive entries can be included in a reusable table without requiring or creating styles. List numbering comes from the mapped source list, independently of its Word style name.

A `referenceStyleId` on an active tuple requires a supplied template with that ID and family. Otherwise the SDK looks for the conventional technical ID or an exact historical technical primary in the reference. It gives Pandoc the matched definition’s current primary so paragraphs and runs use its actual ID and preserve its formatting and links. A readable primary under a different ID requires an explicit binding. Renaming a reference style also requires a positive custom-style flag, the tuple's technical ID or its exact historical technical primary. Recognized native Word styles keep their primaries. An otherwise unmarked style can be reused under its existing primary. Requesting a rename when its custom identity is ambiguous produces a diagnostic. Template styles may omit their primary, type or ID. An omitted type denotes a paragraph style. For an active binding, the SDK can make this type explicit in the copy passed to Pandoc so the saved document uses the original ID. Active bindings require a stable ID and a usable primary. Names and aliases on styles without IDs still participate in collision checks. A reference-bound paragraph role can intentionally retain template formatting in a native note. The implicit stock first-paragraph binding alone leaves note paragraphs in Footnote Text.

With the stock writer, mapped `first-paragraph` passages and automatic first paragraphs share `FirstParagraph`. Editing this style in Word affects both. With the stock template, the generated ID for this role changes from `IDML-P-first-paragraph` in 0.1.4 to `FirstParagraph` in 0.2.0. An unchanged stock helper in a customized template can also be shared. A customized helper requires explicit `referenceStyleId: 'FirstParagraph'` and its existing primary. For independent formatting, choose another name for the tuple and bind a separate reference definition if needed.

The serialized `w:name` and the receipt retain the supplied spelling. Word may trim leading and trailing whitespace when opening the document. A Word primary must contain non-whitespace text legal in an XML attribute and must exclude commas. Commas separate entries in the Word aliases field. The final primary, all preserved aliases and their comma separators must together fit 253 UTF-16 code units. The actual style ID has a separate limit of 253 UTF-16 code units. A short explicit reference ID can bind a role whose generated technical ID exceeds the limit. An active primary reserved by Word for a different family produces a diagnostic, such as using the character style name “Book Title” for a paragraph. The SDK compares an active primary with other primary names and comma-separated aliases across families using NFKC normalization, trimmed and collapsed whitespace, uppercase conversion and a final NFKC normalization. A name collision, ambiguous reference binding, duplicate style ID or tuple, wrong family, or missing required binding produces a diagnostic. The writer verifies the final primary, ID and paragraph or run use. The receipt records each resolved family, role tuple, primary name and style ID in `receipt.options.docx.styles`, and the policy identifier in `receipt.options.docx.policy`. The reference receipt records the hash and content-addressed filename of the original template. When an active paragraph requires an explicit type for Pandoc, the writer receives a private copy named for the hash of its adapted bytes. The SDK qualifies canonical Word document, style and styles-with-effects parts. External targets, noncanonical linked locations, duplicate links, missing targets and inconsistent linked content types produce a diagnostic. Passing the option for another output format fails validation.

The `@spectral_labs/idmlflow/contracts` export contains the Rust-derived engine types, options and request/result validation. `createIdmlClient` exposes individual engine operations, including inspection, Hub and DocBook transformations, style export, editing and release of document handles. An injected `PandocAstPort` can serve projections when it implements `exportAst`, `convertMathMl` and `dispose` for Pandoc 3.9 and JSON API `[1, 23, 1, 1]`.

## Node and CLI

Node hosts import `createNodeIdmlWorkerFactory` and `createNodePandocAstPort` from `@spectral_labs/idmlflow/node`. Supply the factory to `createIdmlClient`. Construct the Pandoc port with a finite `budget`, `timeoutMs` and a `pandocWasmPath` pointing at the verified binary. Pass the port and a resource host to `projectDocument`. Release document handles and dispose both client and port when finished.

For TIFFs, create a caller-owned Node image port and pass it in `projectDocument` options.

```ts
import { openAsBlob } from 'node:fs'
import { projectDocument } from '@spectral_labs/idmlflow'
import { imageMagickAsset } from '@spectral_labs/idmlflow/images'
import { createNodeImageConversionPort } from '@spectral_labs/idmlflow/node'

const imageConversion = createNodeImageConversionPort({
  async loadWasm(signal) {
    signal.throwIfAborted()
    const file = await openAsBlob(magickWasmPath)
    if (file.size !== imageMagickAsset.wasm.bytes) throw new Error('Unexpected codec size')
    const bytes = new Uint8Array(await file.arrayBuffer())
    signal.throwIfAborted()
    return bytes
  },
})
try {
  const output = await projectDocument(client, mapped, { format: 'docx' },
    pandoc, resourceHost, { budget, imageConversion })
  // Save output.bytes and output.receipt.
} finally {
  await imageConversion.dispose()
}
```

The CLI uses the same Rust engine. The `convert` command takes `--mapping`, `--format` and `--pandoc-wasm`; `--reference-doc` selects an Office template. The other commands read their optional settings from `--options` or `--request`. The limits JSON object contains `schemaVersion: 1` and `engine`; conversion additionally uses `pandoc` and a positive `timeoutMs`. CLI output uses exclusive directory creation on supported local APFS and Linux filesystems.

```sh
pnpm cli convert --input selected-assembly --limits limits.json --mapping mapping.json \
  --format docx --output-dir converted --pandoc-wasm assets/pandoc/pandoc.wasm \
  --image-wasm assets/images/magick.wasm
```

## Serving a text snapshot

To supply a separate IDML asset URL, verify and extract the SDK with `verify:sdk MANIFEST ARCHIVE --snapshot DIRECTORY`, and install that directory as a local package. Use `--binary ASSET_DIRECTORY` to extract the matching `idmlflow_bg.wasm` to host-controlled storage. Pass its URL as `wasmAssetUrl`. Each extraction requires a new destination. Both commands accept `--manifest-sha256 DIGEST` to check the independent manifest pin. Keep the external Pandoc program separate and pass its verified bytes through the loader.
