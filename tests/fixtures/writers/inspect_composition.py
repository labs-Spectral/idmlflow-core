"""Read actual writer packages and round-trip Markdown through the same Pandoc version."""
import hashlib
import io
import json
import re
import subprocess
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile
from xml_facts import ns, attr, nodes, string, path

fmt, regions_json, title = sys.argv[1:]
regions = json.loads(regions_json)
data = sys.stdin.buffer.read()
count = len(regions)
headings = [r + " Atlas" for r in regions]
lists = [s + r for r in regions for s in ["Opening list ", "Closing list "]]
anchors, links, body, notes = [], [], [], []
def digest(b):
    return hashlib.sha256(b).hexdigest()

if fmt == "markdown":
    assert subprocess.check_output(["pandoc", "--version"]).splitlines()[0] == b"pandoc 3.9"
    doc = json.loads(subprocess.check_output(["pandoc", "-f", "markdown-smart", "-t", "json"], input=data))
    def tagged(v, kind, skip=None):
        if isinstance(v, dict):
            if v.get("t") == skip and skip: return
            if v.get("t") == kind: yield v["c"]
            for child in v.values(): yield from tagged(child, kind, skip)
        elif isinstance(v, list):
            for child in v: yield from tagged(child, kind, skip)
    def words(v): return " ".join(tagged(v, "Str"))
    assert doc["meta"] == {}
    assert [(c[0], words(c[2])) for c in tagged(doc, "Header")] == [(1, h) for h in headings]
    assert [[a[0], [words(i) for i in items]] for a, items in tagged(doc, "OrderedList")] == [[1, [s]] for s in lists]
    assert [c[1] for c in tagged(doc, "Math")] == [r"\frac{x}{2}"] * count
    assert [words(c) for a, c in tagged(doc, "Span") if "term" in a[1]] == ["Heliotrope"] * count
    assert [words(c) for a, c in tagged(doc, "Div") if "epigraph" in a[1]] == ["Every tide returns."] * count
    for block in doc["blocks"]:
        if words(block).startswith("Point "): anchors.append((next(tagged(block, "Span"))[0][0], words(block)))
    links = [(c[2][0].removeprefix("#"), words(c[1])) for c in tagged(doc, "Link")]
    body = [c[2][0] for c in tagged(doc, "Image", "Note")]
    for r, note in zip(regions, tagged(doc, "Note"), strict=True):
        assert words(note[0]) == "Note " + r and words(note[-1]) == "Second bearing " + r
        notes.append([c[2][0] for c in tagged(note, "Image")])
    text = data.decode()
    assert re.findall(r"Foot call \w+\[\^(\d+)\]", text) == [str(i + 1) for i in range(count)]
else:
    z = ZipFile(io.BytesIO(data))
    def xml(name): return ET.fromstring(z.read(name))
    def fact(p): return [p, digest(z.read(p))]
    def text_of(e): return "".join(string(e).splitlines()).strip()
    def wtext(e): return "".join(n.text or "" for n in nodes(e, ".//w:t"))
    def val(e, name): return attr(e.find(name, ns), "w:val")
    if fmt == "docx":
        doc, foot = xml("word/document.xml"), xml("word/footnotes.xml")
        settings, nums, styles = xml("word/settings.xml"), xml("word/numbering.xml"), xml("word/styles.xml")
        def drawings(tree, part):
            rels = {e.attrib["Id"]:e for e in xml("word/_rels/" + part + ".xml.rels")}
            result = []
            for blip in nodes(tree, ".//a:blip"):
                rel = rels[attr(blip, "r:embed")]
                assert rel.attrib["Type"].endswith("/image") and rel.get("TargetMode", "Internal") == "Internal"
                result.append(fact(path("word/" + part + ".xml", rel.attrib["Target"])))
            return result
        body = drawings(doc, "document")
        calls = [attr(e, "w:id") for e in nodes(doc, ".//w:footnoteReference")]
        assert len(set(calls)) == len(calls) == count
        assert not nodes(doc, './/w:br[@w:type="page"]') and len(nodes(doc, './/w:sectPr')) == 1
        for tree in (settings, doc):
            assert all(attr(e, "w:val") in ("continuous", "eachSect") for e in nodes(tree, ".//w:footnotePr/w:numRestart"))
            assert all(attr(e, "w:val") == "1" for e in nodes(tree, ".//w:footnotePr/w:numStart"))
        by_id = {attr(n, "w:id"): n for n in nodes(foot, "w:footnote")}
        for r, call in zip(regions, calls, strict=True):
            n = by_id[call]
            ps = nodes(n, "w:p")
            assert len(nodes(ps[0], ".//w:footnoteRef")) == 1
            assert [(wtext(p).strip(), val(p, "w:pPr/w:pStyle")) for p in (ps[0], ps[-1])] == [
                ("Note " + r, "FootnoteText"), ("Second bearing " + r, "FootnoteText")]
            notes.append(drawings(n, "footnotes"))
        ps = nodes(doc, ".//w:p")
        assert [wtext(p) for p in ps if nodes(p, 'w:pPr/w:pStyle[@w:val="Heading1"]')] == headings
        assert [wtext(p) for p in ps if nodes(p, 'w:pPr/w:pStyle[@w:val="Title"]')] == ([title] if title else [])
        numbered = [p for p in ps if nodes(p, "w:pPr/w:numPr")]
        assert [wtext(p) for p in numbered] == lists
        ids = [val(p, "w:pPr/w:numPr/w:numId") for p in numbered]
        assert len(set(ids)) == 2 * count
        for i in ids:
            assert val(nums, f'w:num[@w:numId="{i}"]/w:lvlOverride[@w:ilvl="0"]/w:startOverride') == "1"
        assert len(nodes(doc, ".//m:oMath/m:f/m:num")) == len(nodes(doc, ".//m:oMath/m:f/m:den")) == count
        assert len(nodes(doc, './/w:pPr/w:pStyle[@w:val="IDML-P-epigraph"]')) == count
        assert len(nodes(doc, './/w:rPr/w:rStyle[@w:val="IDML-C-term"]')) == count
        assert val(styles, 'w:style[@w:styleId="IDML-C-term"]/w:rPr/w:color') == "275445"
        assert val(styles, 'w:style[@w:styleId="IDML-P-epigraph"]/w:name') == "Opening Quotation"
        assert val(styles, 'w:style[@w:styleId="IDML-C-term"]/w:name') == "Survey Term"
        for p in ps:
            if wtext(p).startswith("Point "): anchors.append((attr(p.find("w:bookmarkStart", ns), "w:name"), wtext(p)))
        links = [(attr(l, "w:anchor"), wtext(l)) for l in nodes(doc, ".//w:hyperlink")]
        text = wtext(doc)
        assert len(set(p for p, _ in body + [row for group in notes for row in group])) == len(set(h for _, h in body + [row for group in notes for row in group]))
        meta = xml("docProps/core.xml")
    else:
        doc, styles, meta = xml("content.xml"), xml("styles.xml"), xml("meta.xml")
        parents = {c: p for p in doc.iter() for c in p}
        def ancestors(e):
            while e in parents:
                e = parents[e]
                yield e
        def image(e): return fact(attr(e, "xlink:href"))
        note_nodes = nodes(doc, ".//text:note")
        for r, n, i in zip(regions, note_nodes, range(1, count+1), strict=True):
            ps = nodes(n, "text:note-body/text:p")
            assert [(text_of(p), attr(p, "text:style-name")) for p in (ps[0], ps[-1])] == [
                ("Note " + r, "Footnote"), ("Second bearing " + r, "Footnote")]
            assert n.findtext("text:note-citation", namespaces=ns) == str(i)
            notes.append([image(e) for e in nodes(n, ".//draw:image")])
        body = [image(e) for e in nodes(doc, ".//draw:image") if not any(p in note_nodes for p in ancestors(e))]
        assert [(attr(e, "text:outline-level"), text_of(e)) for e in nodes(doc, ".//text:h")] == [("1", h) for h in headings]
        assert [text_of(e) for e in nodes(doc, './/text:p[@text:style-name="Title"]')] == ([title] if title else [])
        assert not nodes(doc, ".//text:soft-page-break")
        assert all(attr(e, "fo:break-before") != "page" and attr(e, "fo:break-after") != "page" for e in doc.iter())
        assert [text_of(e) for e in nodes(doc, ".//text:list")] == lists
        assert all(len(nodes(e, "text:list-item")) == 1 and not attr(e,"text:continue-list") for e in nodes(doc, ".//text:list"))
        assert len(nodes(doc, './/text:p[@text:style-name="IDML-P-epigraph"]')) == count
        assert len(nodes(doc, './/text:span[@text:style-name="IDML-C-term"]')) == count
        assert attr(styles.find('.//style:style[@style:name="IDML-C-term"]/style:text-properties',ns), "fo:color") == "#275445"
        assert sum(bool(nodes(xml(attr(o, "xlink:href").strip("./") + "/content.xml"), ".//math:mfrac")) for o in nodes(doc, ".//draw:object")) == count
        for p in nodes(doc, ".//text:p"):
            if text_of(p).startswith("Point "): anchors.append((attr(p.find("text:bookmark",ns),"text:name"), text_of(p)))
        links = [(attr(l,"xlink:href")[1:],text_of(l)) for l in nodes(doc, ".//text:a")]
        text = string(doc)
    dc = "{http://purl.org/dc/elements/1.1/}"
    assert (meta.findtext(".//"+dc+"title") or "") == title
    if title: assert meta.findtext(".//"+dc+"language") == "en-GB"

# Resolve each link back to a point in its own occurrence, including a repeated region.
assert len(anchors) == len(set(k for k,_ in anchors)) == len(links) == 3 * count
for pos, region in enumerate(regions):
    for i in range(3):
        key, label = links[pos * 3 + i]
        assert anchors[pos * 3 + i] == (key, f"Point {i} {region}") and label == f"Visit {i}"
        assert key.startswith(f"ch{pos+1}_")
assert text.count("Image unavailable") == sum(r != "East" for r in regions), text[:100]
print(json.dumps({"body":body, "notes":notes}))
