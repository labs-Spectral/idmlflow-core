"""Create local style qualification variants from the owned native-note fixture."""
from pathlib import Path
from zipfile import ZipFile
import sys

folder = Path(sys.argv[1])
def transform(source, target, edit):
    with ZipFile(source) as src, ZipFile(target, "w") as dst:
        for part in src.infolist():
            dst.writestr(part, edit(part.filename, src.read(part)))

def idml(path, data):
    if path == "Resources/Styles.xml":
        data = data.replace(b"</RootParagraphStyleGroup>", b'<ParagraphStyle Self="first" Name="First"/><ParagraphStyle Self="caption" Name="Caption"/></RootParagraphStyleGroup>')
    if path == "Stories/Book.xml":
        paragraphs = [("chapter", "Heading"), ("body", "Automatic passage"), ("body", "Spacer"),
                      ("first", "Mapped first"), ("quote", "Opening quotation"), ("caption", "Plate caption"), ("items", "Counted item")]
        blocks = ''.join(f'<ParagraphStyleRange AppliedParagraphStyle="{style}"><CharacterStyleRange AppliedCharacterStyle="term"><Content>{label}</Content></CharacterStyleRange><Br/></ParagraphStyleRange>' for style, label in paragraphs)
        blocks = blocks.replace('AppliedParagraphStyle="items"', 'AppliedParagraphStyle="items" NumberingContinue="false" NumberingStartAt="1"')
        data = data.replace(b"<CharacterStyleRange><Content><?ACE 4?>First bearing.", b'<CharacterStyleRange AppliedCharacterStyle="term"><Content><?ACE 4?>First bearing.')
        data = data.replace(b"</Story>", blocks.encode() + b"</Story>")
    return data
transform(Path(__file__).with_name("Archive-notes.idml"), folder / "roles.idml", idml)

def reference(path, data):
    if path == "word/styles.xml":
        styles = b'<w:style w:styleId="PressQuote" w:type="paragraph"><w:name w:val="IDML-P-epigraph"/><w:basedOn w:val="BodyText"/><w:next w:val="Caption"/><w:link w:val="PressCaps"/><w:pPr><w:ind w:left="753"/></w:pPr></w:style><w:style w:styleId="IDML-P-figure-caption" w:type="paragraph"><w:name w:val="Plate Legend"/></w:style><w:style w:styleId="PressCaps" w:type="character" w:customStyle="1"><w:name w:val="Press Emphasis"/><w:rPr><w:color w:val="872345"/></w:rPr></w:style>'
        data = data.replace(b"</w:styles>", styles + b"</w:styles>")
        begin, tail = data.split(b'w:styleId="FirstParagraph">', 1)
        data = begin + b'w:styleId="FirstParagraph">' + tail.replace(b"<w:qFormat />", b'<w:qFormat /><w:pPr><w:ind w:left="579"/></w:pPr>', 1)
    return data
transform(folder / "stock.docx", folder / "house.docx", reference)

def unnamed(path, data):
    if path == "word/styles.xml":
        return data.replace(b"</w:styles>", b'<w:style w:type="paragraph" w:styleId="UnusedHouse"><w:basedOn w:val="BodyText"/></w:style></w:styles>')
    return data
transform(folder / "stock.docx", folder / "unnamed.docx", unnamed)

def optional_styles(path, data):
    if path == "word/styles.xml":
        styles = b'<w:style w:type="paragraph"><w:name w:val="House draft"/></w:style><w:style><w:name w:val="House review"/></w:style><w:style w:styleId="HouseIndex"><w:name w:val="House index"/></w:style><w:style w:styleId="HouseQuote" w:customStyle="1"><w:name w:val="House quotation"/><w:basedOn w:val="BodyText"/></w:style>'
        return data.replace(b"</w:styles>", styles + b"</w:styles>")
    return data
transform(folder / "stock.docx", folder / "optional.docx", optional_styles)
