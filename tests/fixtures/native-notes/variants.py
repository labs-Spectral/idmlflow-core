from pathlib import Path
from zipfile import ZipFile
from xml.etree import ElementTree as ET
import sys

source, folder = sys.argv[1:]
folder = Path(folder)
with ZipFile(source) as archive, ZipFile(folder / "derived.idml", "w") as target:
    for entry in archive.infolist():
        data = archive.read(entry)
        if entry.filename == "Resources/Styles.xml":
            old = b"</RootCharacterStyleGroup>"
            assert old in data
            data = data.replace(old, b'<CharacterStyle Self="anno" Name="Annotation"/><CharacterStyle Self="stress" Name="Stress"/>' + old)
        if entry.filename == "Stories/Book.xml":
            old = b'<ParagraphStyleRange AppliedParagraphStyle="foot"><CharacterStyleRange><Content><?ACE 4?>\tHarbour entry.</Content></CharacterStyleRange>'
            assert old in data
            new = (b'<ParagraphStyleRange id="IdmlNote0" AppliedParagraphStyle="foot">'
                   b'<CharacterStyleRange><Content><?ACE 4?>\t</Content></CharacterStyleRange>'
                   b'<CharacterStyleRange AppliedCharacterStyle="anno"><Content>Harbour&#x2028;entry.</Content>'
                   b'<CharacterStyleRange AppliedCharacterStyle="stress"><Content>Indented.</Content></CharacterStyleRange>'
                   b'</CharacterStyleRange>')
            data = data.replace(old, new)
        target.writestr(entry, data)

with ZipFile(folder / "base.docx") as archive, ZipFile(folder / "house.docx", "w") as target:
    for entry in archive.infolist():
        data = archive.read(entry)
        if entry.filename == "word/styles.xml":
            assert b'<w:style w:type="character" w:styleId="FootnoteReference">' in data
            begin, foot = data.split(b'<w:style w:type="character" w:styleId="FootnoteReference">', maxsplit=1)
            reference, rest = foot.split(b"</w:style>", maxsplit=1)
            if b"<w:rPr>" not in reference:
                reference += b"<w:rPr/>"
            reference = reference.replace(b"<w:rPr>", b'<w:rPr><w:color w:val="812345"/>').replace(b"<w:rPr/>", b'<w:rPr><w:color w:val="812345"/></w:rPr>')
            data = begin + b'<w:style w:type="character" w:styleId="FootnoteReference">' + reference + b"</w:style>" + rest
            begin, foot = data.split(b'<w:style w:type="paragraph" w:styleId="FootnoteText">', maxsplit=1)
            paragraph, rest = foot.split(b"</w:style>", maxsplit=1)
            if b"<w:pPr>" not in paragraph:
                paragraph += b"<w:pPr></w:pPr>"
            paragraph = paragraph.replace(b"<w:pPr>", b'<w:pPr><w:tabs><w:tab w:val="left" w:pos="845"/></w:tabs>')
            data = begin + b'<w:style w:type="paragraph" w:styleId="FootnoteText">' + paragraph + b"</w:style>" + rest
            data = data.replace(b"</w:styles>", b'<w:style w:type="paragraph" w:customStyle="1" w:styleId="HouseNote"><w:name w:val="IDML-P-footnote"/><w:basedOn w:val="BodyText"/><w:next w:val="FootnoteText"/><w:link w:val="FootnoteReference"/><w:pPr><w:ind w:left="360"/></w:pPr></w:style></w:styles>')
            ET.fromstring(data)
        target.writestr(entry, data)

for variant in ["alternate", "default-family", "header"]:
    with ZipFile(folder / "house.docx") as archive, ZipFile(folder / (variant + ".docx"), "w") as target:
        for entry in archive.infolist():
            data = archive.read(entry)
            if variant in ["alternate", "default-family"] and entry.filename.endswith(".xml"):
                data = data.replace(b'"FootnoteText"', b'"HouseFootnoteBody"')
                data = data.replace(b'"FootnoteReference"', b'"HouseFootnoteMarker"')
            if variant == "default-family" and entry.filename == "word/styles.xml":
                typed = b'<w:style w:type="paragraph" w:styleId="HouseFootnoteBody">'
                assert typed in data
                data = data.replace(typed, b'<w:style w:styleId="HouseFootnoteBody">')
            if variant == "header":
                if entry.filename == "word/document.xml":
                    data = data.replace(b"<w:sectPr>", b'<w:sectPr><w:headerReference w:type="default" r:id="rId99"/>')
                if entry.filename == "word/_rels/document.xml.rels":
                    data = data.replace(b"</Relationships>", b'<Relationship Id="rId99" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>')
                if entry.filename == "[Content_Types].xml":
                    data = data.replace(b"</Types>", b'<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>')
            target.writestr(entry, data)
        if variant == "header":
            target.writestr("word/header1.xml", b'<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:bookmarkStart w:id="88" w:name="IdmlNote0"/><w:r><w:t>House header</w:t></w:r><w:bookmarkEnd w:id="88"/></w:p></w:hdr>')
