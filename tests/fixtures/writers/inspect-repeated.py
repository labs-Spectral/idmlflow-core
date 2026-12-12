"""Independent property and drawing-use oracle for the repeated-logo writer case."""
import hashlib
import io
import json
import posixpath
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

fmt = sys.argv[1]
z = ZipFile(io.BytesIO(sys.stdin.buffer.read()))
def xml(name): return ET.fromstring(z.read(name))
dc = "{http://purl.org/dc/elements/1.1/}"
shelf = "archive-shelf-mark"
ids = []
if fmt == "docx":
    metadata = xml("docProps/core.xml")
    custom = [p for p in xml("docProps/custom.xml") if p.get("name") == shelf] if "docProps/custom.xml" in z.namelist() else []
    part = sys.argv[2] if len(sys.argv) > 2 else "document"
    assert part in ("document", "footnotes")
    doc = xml("word/" + part + ".xml")
    rel = {r.attrib["Id"]: r.attrib["Target"] for r in xml("word/_rels/" + part + ".xml.rels")
           if r.get("Type", "").endswith("/image") and r.get("TargetMode", "Internal") == "Internal"}
    ids = [b.attrib["{http://schemas.openxmlformats.org/officeDocument/2006/relationships}embed"]
           for b in doc.findall(".//{http://schemas.openxmlformats.org/drawingml/2006/main}blip")]
    paths = [posixpath.join("word", rel[r]) for r in ids]
elif fmt == "odt":
    metadata = xml("meta.xml")
    meta = "{urn:oasis:names:tc:opendocument:xmlns:meta:1.0}"
    custom = [p for p in metadata.iter(meta+"user-defined") if p.get(meta+"name") == shelf]
    paths = [i.attrib["{http://www.w3.org/1999/xlink}href"] for i in xml("content.xml").iter("{urn:oasis:names:tc:opendocument:xmlns:drawing:1.0}image")]
else:
    opf = next(xml("META-INF/container.xml").iter("{urn:oasis:names:tc:opendocument:xmlns:container}rootfile")).attrib["full-path"]
    metadata = xml(opf)
    custom = []
    op = "{http://www.idpf.org/2007/opf}"
    manifest = {e.get("id"): posixpath.join(posixpath.dirname(opf), e.attrib["href"]) for e in metadata.iter(op+"item")}
    paths = []
    for ref in metadata.iter(op+"itemref"):
        part = manifest[ref.attrib["idref"]]
        for img in xml(part).iter("{http://www.w3.org/1999/xhtml}img"):
            paths.append(posixpath.normpath(posixpath.join(posixpath.dirname(part),img.attrib["src"])))
print(json.dumps({
    "title": metadata.findtext(".//"+dc+"title"), "language": metadata.findtext(".//"+dc+"language"),
    "shelfmark": ["".join(p.itertext()) for p in custom],
    "drawingRelationships": ids, "drawingPaths": paths,
    "drawingSha256": [hashlib.sha256(z.read(p)).hexdigest() for p in paths]
}))
