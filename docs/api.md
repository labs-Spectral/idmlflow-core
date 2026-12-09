# Using IDMLFlow

Install the exact npm version with `npm install --save-exact @spectral_labs/idmlflow@0.1.4` once it is public. A verified tarball is also supported. See the [package installation instructions](../README.md#use-the-package).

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

## Editorial output

Pass a semantic mapping from source paragraph or character styles to editorial roles. Supply `referenceDoc: {filename, bytes}` for a reference DOCX or ODT. The returned `bytes`, `files` and `receipt` describe the main output, sidecars and observed media handling. Markdown links sidecars. DOCX and ODT can embed supported media. Callers should inspect each media disposition before reporting a complete export. Named styles for ODT must exist in the supplied reference.

DOCX places the native footnote marker in the first authored paragraph, including paragraphs wrapped by a role or identifier. The writer keeps later paragraphs and source tabs. Note paragraphs use Word’s Footnote Text unless their role matches a paragraph style in the supplied reference. That style retains its ID, formatting and links to other styles. Body paragraphs can use the same role independently. A note starting with an empty paragraph or structural block produces a writer diagnostic.

The `@spectral_labs/idmlflow/contracts` export contains the Rust-derived engine types, options and request/result validation. `createIdmlClient` exposes individual engine operations, including inspection, Hub and DocBook transformations, style export, editing and release of document handles. An injected `PandocAstPort` can serve projections when it implements `exportAst`, `convertMathMl` and `dispose` for Pandoc 3.9 and JSON API `[1, 23, 1, 1]`.

## Node and CLI

Node hosts import `createNodeIdmlWorkerFactory` and `createNodePandocAstPort` from `@spectral_labs/idmlflow/node`. Supply the factory to `createIdmlClient`. Construct the Pandoc port with a finite `budget`, `timeoutMs` and a `pandocWasmPath` pointing at the verified binary. Pass the port and a resource host to `projectDocument`. Release document handles and dispose both client and port when finished.

The CLI uses the same Rust engine. The `convert` command takes `--mapping`, `--format` and `--pandoc-wasm`; `--reference-doc` selects an Office template. The other commands read their optional settings from `--options` or `--request`. The limits JSON object contains `schemaVersion: 1` and `engine`; conversion additionally uses `pandoc` and a positive `timeoutMs`. CLI output uses exclusive directory creation on supported local APFS and Linux filesystems.

## Serving a text snapshot

To supply a separate IDML asset URL, verify and extract the SDK with `verify:sdk MANIFEST ARCHIVE --snapshot DIRECTORY`, and install that directory as a local package. Use `--binary ASSET_DIRECTORY` to extract the matching `idmlflow_bg.wasm` to host-controlled storage. Pass its URL as `wasmAssetUrl`. Each extraction requires a new destination. Both commands accept `--manifest-sha256 DIGEST` to check the independent manifest pin. Keep the external Pandoc program separate and pass its verified bytes through the loader.
