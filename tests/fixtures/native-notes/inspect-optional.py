"""Read original optional attributes and the actual paragraph binding from a saved DOCX."""
from xml.etree import ElementTree as ET
from zipfile import ZipFile
import json
import sys

w = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
with ZipFile(sys.argv[1]) as archive:
    styles = ET.fromstring(archive.read("word/styles.xml")).findall(w + "style")
    unidentified = [[s.get(w + "type"), s.find(w + "name").get(w + "val")]
                    for s in styles if s.get(w + "styleId") is None]
    quote, = [s for s in styles if s.get(w + "styleId") == "HouseQuote"]
    id_only, = [s for s in styles if s.get(w + "styleId") == "HouseIndex"]
    body = ET.fromstring(archive.read("word/document.xml"))
    passage, = [p for p in body.iter(w + "p") if "".join(t.text or "" for t in p.iter(w + "t")) == "Opening quotation"]
    print(json.dumps(dict(unidentified=unidentified, idOnly=[id_only.get(w + "type"), id_only.find(w + "name").get(w + "val")],
                          quote=[quote.get(w + "type"), quote.find(w + "name").get(w + "val"),
                          quote.find(w + "basedOn").get(w + "val")], use=passage.find(w + "pPr/" + w + "pStyle").get(w + "val"))))
