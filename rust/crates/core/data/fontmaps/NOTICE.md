# MathType symbol data

The native tables adapt the numbered glyphs in the pinned MathType extension and IDML module. The source paths, SHA-256 digests and record counts are in `sources.json`. Module maps retain their upstream BSD notice in `LICENSE-idml2xml.md`. The operator list comes from the operator-elements entity and its explicit percent sign handling. The portable engine reads all tables from its own binary.

IDML module commit `04b4f75f3a286f47f0fc9bb754e45a457454be59`. MathType extension commit `ba260db714e8172458cd9e8e1c4bbc202014b47f`. The extension archive has no root license file. Its Ruby gem has a separate MIT license.

## Upstream map notices

### MathType_MTCode.xml

MathType MTCode encoding

This fontmap is just used as fallback when the fontmap with
the canonical URI http://transpect.io/fontmaps/MathType_MTCode.xml
couldn't be loaded. Currently the mentioned fontmap is stored in
https://github.com/transpect/docx2hub/tree/master/fontmaps
The fontmaps are currently used in transform/xsl/char.xsl

### MT_Extra.xml

MT Extra

### Webdings.xml

Thanks to Alan Wood for providing a comprehensive list with
Webdings character set and equivalent Unicode characters
and allowing us to use it here.

http://www.alanwood.net/demos/webdings.html

### Wingdings.xml

Thanks to Alan Wood for providing a comprehensive list with
Wingdings character set and equivalent Unicode characters
and allowing us to use it here.

http://www.alanwood.net/demos/wingdings.html

### Wingdings_2.xml

Thanks to Alan Wood for providing a comprehensive list with
Wingdings 2 character set and equivalent Unicode characters
and allowing us to use it here.

http://www.alanwood.net/demos/wingdings-2.html

### Wingdings_3.xml

Thanks to Alan Wood for providing a comprehensive list with
Wingdings 3 character set and equivalent Unicode characters
and allowing us to use it here.

http://www.alanwood.net/demos/wingdings-3.html

### Euclid_Extra.xml

Euclid Extra

### Euclid_Fraktur.xml

Euclid Fraktur

### Euclid_Math_One.xml

Euclid Math Two: http://www.dessci.com/en/products/mathtype/misc/euclid_math1_plain.gif

### Euclid_Math_Two.xml

Euclid Math Two: http://www.dessci.com/en/products/mathtype/misc/euclid_math2_plain.gif
