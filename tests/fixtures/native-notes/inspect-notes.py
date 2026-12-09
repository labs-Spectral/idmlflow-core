"""Read the saved package independently of the SDK and its XML parser."""
import json
import sys
from zipfile import ZipFile
from xml.etree import ElementTree as ET

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
with ZipFile(sys.argv[1]) as archive:
    assert archive.testzip() is None
    document, notes, styles, rels, types = [ET.fromstring(archive.read(name)) for name in
        ["word/document.xml", "word/footnotes.xml", "word/styles.xml", "word/_rels/document.xml.rels", "[Content_Types].xml"]]
    assert any(r.get("Target") == "footnotes.xml" and r.get("Type").endswith("/footnotes")
               and r.get("TargetMode") != "External" for r in rels)
    assert any(r.get("PartName") == "/word/footnotes.xml" and r.get("ContentType").endswith("footnotes+xml") for r in types)
    def value(node, attr="val"):
        return node.get(W + attr) if node is not None else None
    calls = [value(n, "id") for n in document.iter(W + "footnoteReference")]
    assert len(calls) == len(set(calls)) == 2
    note_by_id = {value(n, "id"): n for n in notes if not value(n, "type")}
    assert set(calls) == set(note_by_id)
    marker_styles = [value(r.find(W + "rPr/" + W + "rStyle")) for root in [document, notes]
                     for r in root.iter(W + "r") if any(c.tag in [W + "footnoteReference", W + "footnoteRef"] for c in r)]

    paragraphs = [note_by_id[n].findall(W + "p") for n in calls]
    facts = {"markerStyles": marker_styles, "counts": [len(ps) for ps in paragraphs],
             "markers": [[len(list(p.iter(W + "footnoteRef"))) for p in ps] for ps in paragraphs],
             "text": [["".join(t.text or "" for t in p.iter(W + "t")) for p in ps] for ps in paragraphs],
             "styles": [value(p.find(W + "pPr/" + W + "pStyle")) for ps in paragraphs for p in ps],
             "bodyStyles": [value(n) for n in document.iter(W + "pStyle")],
             "bookmarks": [value(n, "name") for n in notes.iter(W + "bookmarkStart")],
             "runs": [value(n) for n in notes.iter(W + "rStyle")],
             "italic": any(True for _ in notes.iter(W + "i")), "breaks": len(list(notes.iter(W + "br")))}
    facts["italicAnnotation"] = any(
        r.find(W + "rPr/" + W + "i") is not None and value(r.find(W + "rPr/" + W + "rStyle")) == "IDML-C-annotation"
        for r in notes.iter(W + "r"))
    if "word/_rels/footnotes.xml.rels" in archive.namelist():
        note_rels = ET.fromstring(archive.read("word/_rels/footnotes.xml.rels"))
        targets = {r.get("Id"): r.get("Target") for r in note_rels if r.get("TargetMode") == "External"}
        rid = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"
        facts["linkTargets"] = [targets[link.get(rid)] for link in notes.iter(W + "hyperlink") if link.get(rid)]
    house = next((s for s in styles if value(s, "styleId") == "HouseNote"), None)
    if house is not None:
        facts["house"] = [value(house.find(W + prop)) for prop in ["name", "basedOn", "next", "link"]]
        facts["indent"] = value(house.find(W + "pPr/" + W + "ind"), "left")
        native = {value(s.find(W + "name")): s for s in styles}
        facts["nativeBodyType"] = value(native["Footnote Text"], "type")
        facts["tab"] = value(native["Footnote Text"].find(".//" + W + "tab"), "pos")
        facts["markerColor"] = value(native["Footnote Reference"].find(".//" + W + "color"))
    facts["headerBookmarks"] = []
    for rel in rels:
        if rel.get("Type").endswith("/header"):
            header = ET.fromstring(archive.read("word/" + rel.get("Target")))
            starts = list(header.iter(W + "bookmarkStart"))
            assert [value(s, "id") for s in starts] == [value(e, "id") for e in header.iter(W + "bookmarkEnd")]
            assert "".join(t.text or "" for t in header.iter(W + "t")) == "House header"
            facts["headerBookmarks"].extend(value(n, "name") for n in starts)
    print(json.dumps(facts))
