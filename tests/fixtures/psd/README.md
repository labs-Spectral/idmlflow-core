# PSD export qualification fixtures

The artwork is original to this test. Photoshop 26.11.2 saved the two linked
12 × 8 RGB/8 PSDs with a composite and transparency. Each has a red layer and
a 50%-opacity blue layer. The two source files have the same name and different
composites because the blue layer is hidden in the second file. The PSDs were saved without an embedded ICC profile. Photoshop authoring
metadata and the saved composite stay intact.

InDesign 22.0.0.104 exported the IDML files linked to the primary PSD. Each file
contains two placements of the same source. The second placement turns off the
blue layer. InDesign records this in `OriginalVisibility` and
`CurrentVisibility` on its own `GraphicLayer` element. The source image and
the IDML archive entries are unmodified. Test assembly paths provide the linked
bytes explicitly. The saved absolute paths are from the scratch fixture folder.

`pixels.json` contains RGBA samples from Photoshop's own PNG exports and the
SHA-256 hashes of those PNGs. To reproduce, use the scripts in a scratch folder
with `Links/` and `alternate/Links/` directories. For mixed media, copy
`../images/rgba.tif` to `Links/native.tif` and supply the two original flat
controls `Links/native.png` and `Links/native.jpg`. ImageMagick's native CLI
can extract the oracle samples with `-depth 8 RGBA:-`. The writer test compares
the delivered bytes using the repository's independent PNG reader.
