"""Resolve the actual Office navigation retained after scoped link review."""
from io import BytesIO
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile
from xml_facts import attr, nodes

fmt = sys.argv[1]
z = ZipFile(BytesIO(sys.stdin.buffer.read()))
if fmt == "docx":
    doc = ET.fromstring(z.read("word/document.xml"))
    rels = {r.get("Id"):r for r in ET.fromstring(z.read("word/_rels/document.xml.rels"))}
    def text(e): return "".join(t.text or "" for t in nodes(e, ".//w:t"))
    def target(e):
        anchor = attr(e, "w:anchor")
        if anchor: return "#" + anchor
        rel = rels[attr(e, "r:id")]
        assert rel.get("Type").endswith("/hyperlink")
        return rel.attrib["Target"]
    hyperlinks = [(text(l), target(l)) for l in nodes(doc, ".//w:hyperlink")]
    anchors = {attr(a, "w:name") for a in nodes(doc, ".//w:bookmarkStart")}
else:
    doc = ET.fromstring(z.read("content.xml"))
    def text(e): return "".join(e.itertext()).strip()
    hyperlinks = [(text(l), attr(l, "xlink:href")) for l in nodes(doc, ".//text:a")]
    anchors = {attr(a, "text:name") for a in nodes(doc, ".//text:bookmark") + nodes(doc, ".//text:bookmark-start")}
for label in ["label3", "label4", "continued", "excluded", "missing", "filtered", "duplicate"]:
    assert label in text(doc) and label not in [s for s,_ in hyperlinks], (fmt,label)
assert ("label0", "https://example.test/report") in hyperlinks
assert ("label11", "https://example.test/view?name=Other.indd") in hyperlinks
targets = [href for label,href in hyperlinks if label == "chapter"]
assert len(targets) == 2
for pos, target in enumerate(targets):
    assert target.startswith(f"#ch{pos+1}_") and target[1:] in anchors
