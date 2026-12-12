"""Deterministic owned IDML for qualification of the four editorial writers."""
from io import BytesIO
import sys
from zipfile import ZipFile, ZipInfo

ns = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"
family = "NumberingList/Book"
styles = f'''<p:Styles xmlns:p="{ns}"><RootParagraphStyleGroup>
<ParagraphStyle Self="chapter" Name="Chapter"/><ParagraphStyle Self="quote" Name="Quote"/>
<ParagraphStyle Self="body" Name="Body"/>
<ParagraphStyle Self="items" Name="Items" BulletsAndNumberingListType="NumberedList" NumberingFormat="1, 2, 3, 4..." NumberingExpression="^#.^t" NumberingLevel="1" AppliedNumberingList="{family}"/>
<ParagraphStyle Self="bullets" Name="Bullets" BulletsAndNumberingListType="BulletList" NumberingLevel="2" AppliedNumberingList="{family}"/>
</RootParagraphStyleGroup><RootCharacterStyleGroup><CharacterStyle Self="term" Name="Term"/></RootCharacterStyleGroup></p:Styles>'''
design = f'''<Document xmlns:p="{ns}"><NumberingList Self="{family}" ContinueNumbersAcrossStories="false" ContinueNumbersAcrossDocuments="false"/>
<p:Styles src="Resources/Styles.xml"/><p:Spread><Spread ItemTransform="0 1 -1 0 0 0"><TextFrame Self="frame" ParentStory="story" PreviousTextFrame="n" NextTextFrame="n"/></Spread></p:Spread><p:Story src="Stories/Book.xml"/></Document>'''

def para(style, runs, attrs=""):
    return f'<ParagraphStyleRange AppliedParagraphStyle="{style}" {attrs}>{runs}<Br/></ParagraphStyleRange>'

def run(text):
    return f'<CharacterStyleRange><Content>{text}</Content></CharacterStyleRange>'

def figure(i, path, caption):
    return para("body", f'<CharacterStyleRange><Rectangle Self="figure-{i}"><ObjectExportOption CustomAltText="Plate {i}"/><Caption><Content>{caption}</Content></Caption><Image Self="graphic-{i}"><Link LinkResourceURI="{path}"/></Image></Rectangle></CharacterStyleRange>')

story = para("chapter", run("Meridian Atlas"), 'id="meridian"')
story += para("quote", run("Every tide returns."))
story += para("body", '<CharacterStyleRange AppliedCharacterStyle="term"><Content>Heliotrope</Content></CharacterStyleRange>' + run(" co\u00adoperate 12\u2009345 Links/east/photo.png"))
story += para("items", run("Outer entry"), 'NumberingContinue="false" NumberingStartAt="1"')
story += para("bullets", run("Nested entry"))
story += para("items", run("Next entry"), 'NumberingContinue="true"')
story += para("body", f'<CharacterStyleRange><Content>Foot call</Content><Footnote Self="note">{para("body",run("Footnote on tides"))}</Footnote></CharacterStyleRange>')
story += para("body", '<CharacterStyleRange><Content>Ratio </Content><MathToolsML><math xmlns="http://www.w3.org/1998/Math/MathML"><mfrac><mi>x</mi><mn>2</mn></mfrac></math></MathToolsML></CharacterStyleRange>')
cells = ''.join(f'<Cell Name="{col}:{row}" ColumnSpan="{span}">{para("body",run(value))}</Cell>' for col,row,span,value in [(0,0,2,"Merged head"), (0,1,1,"East"), (1,1,1,"West")])
story += para("body",f'<CharacterStyleRange><Table Self="grid" ColumnCount="2" HeaderRowCount="1" BodyRowCount="1" FooterRowCount="0">{cells}</Table></CharacterStyleRange>')
if "no-images" not in sys.argv:
    story += figure(0, "Links/plate.tif", "Archival plate caption")
    story += figure(1, "Links/east/photo.png", "Eastern plate")
    story += figure(2, "Links/west/photo.png", "Western plate")
story += para("chapter", run("Return Passage"), 'id="return-passage"')
story += para("body", run("Harbour lights mark the return."))
if "endnote" in sys.argv:
    story += para("body", '<CharacterStyleRange><Content>End call</Content><Endnote Self="call" EndnoteTextRange="endbody"/></CharacterStyleRange>')
    story += f'<EndnoteRange Self="endbody" SourceEndnote="call">{para("body",run("Endnote on tides"))}</EndnoteRange>'
if "chapter-east" in sys.argv or "chapter-west" in sys.argv:
    region = "Eastern" if "chapter-east" in sys.argv else "Western"
    story = story.replace("Meridian Atlas", region + " Atlas").replace("Links/plate.tif", "Links/invalid.png")
if "note-images" in sys.argv:
    story = figure(1, "Links/plate.webp", "Shared plate")
    note = para("body", run("Note plates")) + figure(2, "Links/detail.png", "Detail") + figure(3, "Links/plate.webp", "Shared plate")
    story += para("body", f'<CharacterStyleRange><Content>See plates</Content><Footnote Self="note">{note}</Footnote></CharacterStyleRange>')
if "compose" in sys.argv:
    region = sys.argv[sys.argv.index("compose") + 1]
    # Both sources deliberately reuse every native ID, list family and link source.
    assert region.isalpha()
    first = para("items", run("Opening list " + region), 'NumberingContinue="false" NumberingStartAt="1"')
    last = para("items", run("Closing list " + region), 'NumberingContinue="false" NumberingStartAt="1"')
    story = first + para("chapter", run(region + " Atlas"), 'id="meridian"')
    story += para("quote", run("Every tide returns."))
    story += para("body", '<CharacterStyleRange AppliedCharacterStyle="term"><Content>Heliotrope</Content></CharacterStyleRange>')
    story += para("body", '<CharacterStyleRange><Content>Ratio </Content><MathToolsML><math xmlns="http://www.w3.org/1998/Math/MathML"><mfrac><mi>x</mi><mn>2</mn></mfrac></math></MathToolsML></CharacterStyleRange>')
    # Identical basenames in the two native folders; one also supplies a decoy.
    def image(i, name):
        return figure(i, f"file:///Studio/{region}/Links/{name}", "Caption " + str(i))
    story += image(1, "photo.png") + image(2, "photo.png") + image(3, "plate.tif")
    story += image(4, "absent.png")
    note = para("body", run("Note " + region)) + image(5, "%C3%89preuve%20%25%23.jpg") + para("body", run("Second bearing " + region))
    story += para("body", f'<CharacterStyleRange><Content>Foot call {region}</Content><Footnote Self="note">{note}</Footnote></CharacterStyleRange>')
    relations = ""
    for i, target in enumerate(["harbour", "survey" + "x" * 50 + "A", "survey" + "x" * 50 + "a"]):
        story += para("body", f'<CharacterStyleRange><ParagraphDestination Self="{target}" DestinationUniqueKey="{i}"/><Content>Point {i} {region}</Content></CharacterStyleRange>')
        story += para("body", f'<CharacterStyleRange><HyperlinkTextSource Self="source{i}"><Content>Visit {i}</Content></HyperlinkTextSource></CharacterStyleRange>')
        relations += f'<Hyperlink Self="link{i}" Source="source{i}" DestinationUniqueKey="{i}"><Properties><Destination type="object">{target}</Destination></Properties></Hyperlink>'
    story += last
    design = design.replace("</Document>", relations + "</Document>")
parts = []
if "media-directory" in sys.argv:
    story += figure(3, "Links/plate.tif", "Repeated archival plate")
    story += figure(4, "file:///Archive/Links/%C3%89preuve%20%25%23.jpg", "Reference photo")
if "tiff" in sys.argv:
    from base64 import b64encode
    from hashlib import sha256
    from pathlib import Path

    fixtures = Path(__file__).resolve().parents[1] / "images"
    linked = (fixtures / "rgb.tif").read_bytes()
    internal = (fixtures / "palette.tif").read_bytes()
    embedded = b64encode((fixtures / "gray-oriented-icc.tif").read_bytes()).decode()
    story += figure(3, "Links/plate.tif", "Repeated archival plate")
    story += figure(4, "../Links/internal.tif", "Package plate")
    story += figure(5, "stored.tif", "Embedded plate").replace(
        '<Link LinkResourceURI="stored.tif"', f'<Properties><Contents>{embedded}</Contents></Properties><Link StoredState="Embedded" LinkResourceURI="stored.tif"'
    )
    parts.append(("Links/internal.tif", internal))
    parts.append((f"idmlflow-tiff-{sha256(linked).hexdigest()}.png", b"reserved package path"))
out = BytesIO()
with ZipFile(out, "w") as archive:
    for path, xml in [("designmap.xml",design),("Resources/Styles.xml",styles),("Stories/Book.xml",f'<p:Story xmlns:p="{ns}"><Story Self="story">{story}</Story></p:Story>')]:
        archive.writestr(ZipInfo(path), xml.encode())
    for path, data in parts:
        archive.writestr(ZipInfo(path), data)
sys.stdout.buffer.write(out.getvalue())
