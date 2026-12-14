# Linked color-mode fixtures

These are original test patterns and linked layouts authored for IDMLFlow. Photoshop 2025 (26.11.2) saved the PSD and TIFF patterns. InDesign 2027 (22.0.0.104) placed them and exported the two chapters. The portable IDML copies change LinkResourceURI paths to the fixture tree. The two chapter folders each contain their own basename-scoped links.

| Chapter | Place | File | Purpose |
| --- | ---: | --- | --- |
| 1 | 1 | `Links/gray-layered.psd` | Gray 8-bit, transparent and half-opacity pixels, no embedded ICC |
| 1 | 2 | `Links/gray-layered-original-icc.psd` | Same Photoshop composite, with original synthetic Gamma 1.8 Gray ICC added as a PSD image resource |
| 1 | 3 | `Links/bitmap-width13.psd` | Photoshop Bitmap, 13 × 5. White and black runs cross byte boundaries. |
| 1 | 4 | `Links/bitmap-min-is-black.tif` | Synthetic TIFF with the same bitmap, min-is-black |
| 1 | 5 | `Links/bitmap-photoshop.tif` | Native Photoshop LZW TIFF with the same bitmap, min-is-white |
| 1 | 6 | `Links/native.png` | Original RGB control from IDMLFlow's first PSD qualification |
| 1 | 7 | `Links/duotone-two-inks.psd` | Photoshop Duotone with two original inks, their own curves and configured overprint |
| 2 | 1 | `alternate/Links/gray-layered.psd` | Identical basename, different opaque gray composite |
| 2 | 2 | `alternate/Links/bitmap-width13.psd` | Byte-for-byte copy of the chapter 1 bitmap PSD |
| 2 | 3 | `alternate/Links/native.jpg` | Original RGB control from IDMLFlow's first PSD qualification |
| 2 | 4 | `alternate/Links/cmyk-untagged.psd` | Native CMYK chart, saved without a document ICC profile |

The additional `Links/named-inks.tif` carries two inks named Original navy ink and Original warm ink. Its TIFF 6.0 tags specify separated color, `InkSet=2` and `NumberOfInks=2`. libtiff reads both ink names. Photoshop 26.11.2 rejected this exact file on open, so the fixture covers refusal and supplies no Photoshop oracle for the ink appearance. `Links/bitmap-min-is-white.tif` is the uncompressed synthetic counterpart to the native Photoshop TIFF. `Links/cmyk-untagged.tif` covers the same untagged CMYK chart in TIFF.

## Pixel references

The `references/*.rgba` files are raw interleaved RGBA8 samples in row-major order. ImageMagick extracted the samples from direct Photoshop PNG exports. The fixture contains the pixel bytes and no ICC profiles from Adobe or Apple.

- `gray.rgba` and `alternate-gray.rgba` are 19 × 7 raw grayscale or grayscale-alpha PNG samples. The `gray-adobe-icc-srgb.rgba` reference shows the first gray composite rendered to sRGB from the locally embedded Dot Gain 15% profile. `gray-original-icc-srgb.rgba` is the same Photoshop conversion from the original Gamma 1.8 Gray ICC fixture.
- `bitmap.rgba` is 13 × 5. Both synthetic TIFF polarities and the native Photoshop TIFF decode to these same pixels.
- `cmyk-srgb.rgba` is 20 × 12. The original ten-patch chart used a private copy of U.S. Web Coated (SWOP) v2. Photoshop converted the chart to sRGB using relative colorimetric intent, Black Point Compensation and no dithering.
- `duotone.rgba` and `duotone-gray.rgba` are 20 × 6. Photoshop converted the original Duotone witness to RGB, then to sRGB with relative colorimetric intent and Black Point Compensation. The gray reference is the document before two inks were applied. Their maximum ΔE76 is 28.00. The gray approximation and the two-ink render therefore have distinct test evidence.

The original grayscale profile is a D50 ICC v2.1 profile with a gamma of 1.8, created with LittleCMS for this fixture. The Photoshop Duotone was configured using an original .ADO data file authored from Adobe's public format description. The independently saved Photoshop PSD carries instrumented ink names, colors and curves, with no basis in shipped Photoshop presets. Adobe documents the separate .ADO preset format. The color-mode data in a Duotone PSD remains undocumented. [Adobe Photoshop file formats specification](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/) · [TIFF 6.0, separated images](https://pdfa.org/wp-content/uploads/2020/07/TIFF6.pdf#page=70)

## Writer verification

`tests/node/psd-writers.test.mjs` checks the bytes actually written by DOCX, ODT and Markdown, including paths and the composition receipt. The public chapters exercise grayscale, both bitmap polarities, reused content, same-name links and localized refusals. Run these tests with the built SDK, the pinned ImageMagick and Pandoc WASM, and Node 24.

The optional Photoshop ICC run takes `IDMLFLOW_PRIVATE_COLOR_FIXTURES`. Point it at a local directory with `color-icc-proof.idml` and the original `gray-layered-icc.psd`, `gray-layered-icc.tif`, `cmyk-icc.psd` and `cmyk-icc.tif`. They contain profiles from the authoring installation. The local Figure 1.1 regression also takes `IDMLFLOW_PRIVATE_FIGURE_PSD` and `IDMLFLOW_PRIVATE_FIGURE_TIFF`. It checks the 1300 × 789 sample hash after writing each format.
