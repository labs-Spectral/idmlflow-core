"""Read-only structure oracle for the exact bytes emitted by the browser."""
import hashlib
import io
import json
import posixpath
import subprocess
import sys
from xml.etree import ElementTree as E
from zipfile import ZipFile

fmt = sys.argv[1]
data = sys.stdin.buffer.read()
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
seen = dict(media=[],imageRefs=[],styles={},note="",text="",merged=False,nested=False,heading=False,equation=False)
if fmt == "markdown":
    assert subprocess.check_output(["pandoc","--version"]).splitlines()[0] == b"pandoc 3.9"
    doc=json.loads(subprocess.check_output(["pandoc","--from=markdown-smart","--to=json"],input=data))
    assert doc["pandoc-api-version"] == [1,23,1,1]
    def descendants(v, tag):
        if isinstance(v,list):
            for item in v: yield from descendants(item,tag)
        elif isinstance(v,dict):
            if v.get("t")==tag: yield v["c"]
            for item in v.values(): yield from descendants(item,tag)
    seen["text"] = data.decode()
    seen["note"] = " ".join(s for n in descendants(doc,"Note") for s in descendants(n,"Str"))
    seen["equation"] = ["InlineMath",r"\frac{x}{2}"] in [[mode["t"],tex] for mode,tex in descendants(doc,"Math")]
    seen["merged"] = any(row[1][0][3] == 2 for t in descendants(doc,"Table") for row in t[3][1])
    seen["nested"] = any(list(descendants(items,"BulletList")) for _,items in descendants(doc,"OrderedList"))
    seen["heading"] = any(level==1 and attrs[0]=="meridian" and list(descendants(inlines,"Str"))==["Meridian","Atlas"] for level,attrs,inlines in descendants(doc,"Header"))
    seen["classNames"] = [c for t in ["Div","Span"] for a,_ in descendants(doc,t) for c in a[1]]
    seen["imageRefs"] = [target[0] for _,_,target in descendants(doc,"Image")]
else:
    z = ZipFile(io.BytesIO(data))
    def xml(name): return E.fromstring(z.read(name))
    if fmt == "docx":
        doc,styles,rels,foot = (xml(name) for name in ["word/document.xml","word/styles.xml","word/_rels/document.xml.rels","word/footnotes.xml"])
        by_id = {attr(s,"w:styleId"):s for s in nodes(styles,"w:style")}
        prs=nodes(doc,".//w:p")
        def paragraph(marker): return next(p for p in prs if marker in string(p))
        def sty(e,target,kind):
            s=by_id[attr(e.find(target,ns),"w:val")]
            assert attr(s,"w:type")==kind
            return s
        def style_name(s): return attr(s.find("w:name",ns),"w:val")
        quote=sty(paragraph("Every tide"),"w:pPr/w:pStyle","paragraph")
        term=sty(next(r for r in nodes(doc,".//w:r") if "Heliotrope" in string(r)),"w:rPr/w:rStyle","character")
        seen["styles"]=dict(epigraph=style_name(quote),term=style_name(term))
        color=term.find("w:rPr/w:color",ns)
        if color is not None: seen["referenceColor"]=attr(color,"w:val")
        seen["heading"]=style_name(sty(paragraph("Meridian Atlas"),"w:pPr/w:pStyle","paragraph")).lower()=="heading 1"
        seen["merged"]=any(attr(e,"w:val")=="2" for e in nodes(doc,".//w:gridSpan"))
        def level(marker): return int(attr(paragraph(marker).find("w:pPr/w:numPr/w:ilvl",ns),"w:val"))
        seen["nested"]=level("Nested entry")>level("Outer entry")
        seen["equation"]=bool(nodes(doc,".//m:oMath/m:f/m:num")) and bool(nodes(doc,".//m:oMath/m:f/m:den"))
        ids=[attr(e,"w:id") for e in nodes(doc,".//w:footnoteReference")]
        seen["note"]=" ".join(string(n) for n in nodes(foot,"w:footnote") if attr(n,"w:id") in ids)
        images={e.get("Id"):path("word/document.xml",e.get("Target")) for e in rels if e.get("Type","").endswith("/image")}
        seen["imageRefs"]=[images[attr(e,"r:embed")] for e in nodes(doc,".//a:blip")]
        seen["text"]=" ".join("".join("\u00ad" if n.tag=="{"+ns["w"]+"}softHyphen" else (n.text or "") for n in p.iter() if n.tag in ["{"+ns["w"]+"}t","{"+ns["w"]+"}softHyphen"]) for p in prs)
        media=[n for n in z.namelist() if n.startswith("word/media/")]
    elif fmt == "odt":
        doc,styles=xml("content.xml"),xml("styles.xml")
        prs=nodes(doc,".//text:p")
        def style(e,family):
            name=attr(e,"text:style-name")
            return next(s for s in nodes(styles,".//style:style") if attr(s,"style:name")==name and attr(s,"style:family")==family)
        quote=style(next(p for p in prs if "Every tide" in string(p)),"paragraph")
        term=style(next(e for e in nodes(doc,".//text:span") if "Heliotrope" in string(e)),"text")
        seen["styles"]=dict(epigraph=attr(quote,"style:name"),term=attr(term,"style:name"))
        seen["referenceColor"]=attr(term.find("style:text-properties",ns),"fo:color").lstrip("#")
        seen["text"]=" ".join(string(p) for p in prs)
        seen["heading"]=any(attr(h,"text:outline-level")=="1" and "Meridian Atlas" in string(h) for h in nodes(doc,".//text:h"))
        seen["merged"]=any(attr(c,"table:number-columns-spanned")=="2" for c in nodes(doc,".//table:table-cell"))
        seen["nested"]=any("Nested entry" in string(l) for l in nodes(doc,".//text:list/text:list-item/text:list"))
        seen["note"]=" ".join(string(n) for n in nodes(doc,".//text:note") if attr(n,"text:note-class")=="footnote")
        seen["imageRefs"]=[attr(i,"xlink:href") for i in nodes(doc,".//draw:image")]
        seen["equation"]=any(nodes(xml(attr(o,"xlink:href").strip("./")+"/content.xml"),".//math:mfrac") for o in nodes(doc,".//draw:object"))
        media=[n for n in z.namelist() if n.startswith("Pictures/")]
    else:
        opf=nodes(xml("META-INF/container.xml"),".//container:rootfile")[0].get("full-path")
        package=xml(opf)
        manifest={i.get("id"):i for i in nodes(package,"opf:manifest/opf:item")}
        spine=[manifest[i.get("idref")] for i in nodes(package,"opf:spine/opf:itemref")]
        nav=next(i for i in manifest.values() if "nav" in i.get("properties","").split())
        navfile=path(opf,nav.get("href"))
        navtarget=next(a.get("href") for a in nodes(xml(navfile),".//h:a") if "Return Passage" in string(a))
        chapter=path(navfile,navtarget.split("#")[0])
        assert chapter in [path(opf,i.get("href")) for i in spine]
        seen["chapterHref"]=navtarget
        chapters=[(path(opf,i.get("href")),xml(path(opf,i.get("href")))) for i in spine]
        seen["text"]=" ".join(string(x) for _,x in chapters)
        seen["heading"]=any("Meridian Atlas" in string(h) for _,x in chapters for h in nodes(x,".//h:h1"))
        seen["merged"]=any(h.get("colspan")=="2" for _,x in chapters for h in nodes(x,".//h:th"))
        seen["nested"]=any("Nested entry" in string(l) for _,x in chapters for l in nodes(x,".//h:ol/h:li/h:ul"))
        seen["equation"]=any(nodes(x,".//math:math//math:mfrac") for _,x in chapters)
        seen["imageRefs"]=[path(n,i.get("src")) for n,x in chapters for i in nodes(x,".//h:img")]
        seen["classNames"]=[c for _,x in chapters for e in x.iter() for c in e.get("class","").split()]
        for n,x in chapters:
            for a in nodes(x,".//h:a"):
                if attr(a,"epub:type")=="noteref":
                    target,anchor=a.get("href").split("#")
                    targetDoc=xml(path(n,target)) if target else x
                    seen["note"] += string(next(e for e in targetDoc.iter() if e.get("id")==anchor))
        media=[path(opf,i.get("href")) for i in manifest.values() if i.get("media-type","").startswith("image/")]
    seen["media"]=[dict(path=n,sha256=hashlib.sha256(z.read(n)).hexdigest()) for n in media]
    assert sorted(seen["imageRefs"])==sorted(media)
seen["placeholderText"]=next((w for w in seen["text"].split() if "plate.tif" in w),"")
print(json.dumps(seen,ensure_ascii=False))
