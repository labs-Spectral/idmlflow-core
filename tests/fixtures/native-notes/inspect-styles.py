from zipfile import ZipFile
from xml.etree import ElementTree as E
import sys, json

w = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
with ZipFile(sys.argv[1]) as z:
    def part(name): return E.fromstring(z.read("word/" + name + ".xml"))
    def val(e, path, attribute="val"):
        node = e.find("/".join(w + local for local in path.split("/")))
        return node.get(w + attribute) if node is not None else None
    styles = {}
    for s in part("styles").findall(w + "style"):
        id = s.get(w + "styleId")
        assert id not in styles
        styles[id] = [s.get(w + "type"), val(s,"name"), val(s,"basedOn"), val(s,"next"), val(s,"link"), val(s,"pPr/ind","left"), val(s,"rPr/color")]
    body = {}
    for p in part("document").iter(w + "p"):
        text = "".join(t.text or "" for t in p.iter(w + "t"))
        body[text] = [val(p,"pPr/pStyle"), [val(r,"rPr/rStyle") for r in p.iter(w + "r")], val(p,"pPr/numPr/numId"), val(p,"pPr/numPr/ilvl")]
    num, level = body["Counted item"][2:]
    numbering = part("numbering")
    actual = next(n for n in numbering.findall(w + "num") if n.get(w + "numId") == num)
    abstract = next(n for n in numbering.findall(w + "abstractNum") if n.get(w + "abstractNumId") == val(actual,"abstractNumId"))
    lvl = next(n for n in abstract.findall(w + "lvl") if n.get(w + "ilvl") == level)
    notes = [val(p,"pPr/pStyle") for p in part("footnotes").iter(w + "p") if list(p.iter(w + "t"))]
    note_runs = [val(r, "rPr/rStyle") for r in part("footnotes").iter(w + "r") if "First bearing." in "".join(t.text or "" for t in r.iter(w + "t"))]
    print(json.dumps(dict(styles=styles, body=body, numbering=val(lvl,"numFmt"), notes=notes, noteRuns=note_runs)))
