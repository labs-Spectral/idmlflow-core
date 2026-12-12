import posixpath

ns = {
    "w":"http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "m":"http://schemas.openxmlformats.org/officeDocument/2006/math",
    "r":"http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "a":"http://schemas.openxmlformats.org/drawingml/2006/main",
    "rel":"http://schemas.openxmlformats.org/package/2006/relationships",
    "style":"urn:oasis:names:tc:opendocument:xmlns:style:1.0",
    "text":"urn:oasis:names:tc:opendocument:xmlns:text:1.0",
    "draw":"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0",
    "table":"urn:oasis:names:tc:opendocument:xmlns:table:1.0",
    "fo":"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0",
    "xlink":"http://www.w3.org/1999/xlink",
    "h":"http://www.w3.org/1999/xhtml", "math":"http://www.w3.org/1998/Math/MathML",
    "container":"urn:oasis:names:tc:opendocument:xmlns:container", "opf":"http://www.idpf.org/2007/opf",
    "epub":"http://www.idpf.org/2007/ops",
}
def attr(e, name, default=None):
    prefix, local = name.split(":")
    return e.get("{"+ns[prefix]+"}"+local,default)
def nodes(e,path): return e.findall(path,ns)
def string(e): return "".join(e.itertext())
def path(base, target): return posixpath.normpath(posixpath.join(posixpath.dirname(base),target))
