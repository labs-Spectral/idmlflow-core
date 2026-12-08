# Pandoc 3.9 browser bridge

The initialization of WASI, the GHC reactor and the conversion files in
`../runtime.ts` adapts the MIT-licensed [upstream JavaScript bridge](https://github.com/jgm/pandoc/blob/19c1f6552b12c70741674f509f8064ae506f29db/wasm/pandoc.js).
The upstream notice is reproduced in LICENSE. IDMLFlow loads explicit verified
bytes, resolves the pinned WASI shim locally, counts UTF-8 option bytes, bounds
file writes and supplies isolated request files and binary results. Distinct
inodes let GHC lock simultaneously open files in the in-memory filesystem. Its browser
client serializes calls and owns the lifetime of the Worker.

The separately acquired Pandoc program is GPL-2.0-or-later. Its
[upstream license](https://github.com/jgm/pandoc/blob/19c1f6552b12c70741674f509f8064ae506f29db/COPYING.md)
is reproduced verbatim in PANDOC-COPYING.md. The source commit, release archive, extracted binary
and glue hashes are recorded in `../asset-manifest.json`. The WASI shim
`@bjorn3/browser_wasi_shim@0.3.0` is MIT OR Apache-2.0. The DOM-independent
HTML parser [parse5 7.3.0](https://github.com/inikulin/parse5/tree/d34155ca54783a382f6b5ecc1803c770553c19e6)
is MIT. Its dependency [entities 6.0.1](https://github.com/fb55/entities/tree/9f7ca4c7b759151add244744deb2b99932f6048c)
is BSD-2-Clause. The package build includes their notices in DEPENDENCIES.md.
