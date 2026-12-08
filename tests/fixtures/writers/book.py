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
story += figure(0, "Links/plate.tif", "Archival plate caption")
story += figure(1, "Links/east/photo.png", "Eastern plate")
story += figure(2, "Links/west/photo.png", "Western plate")
story += para("chapter", run("Return Passage"), 'id="return-passage"')
story += para("body", run("Harbour lights mark the return."))
if "endnote" in sys.argv:
    story += para("body", '<CharacterStyleRange><Content>End call</Content><Endnote Self="call" EndnoteTextRange="endbody"/></CharacterStyleRange>')
    story += f'<EndnoteRange Self="endbody" SourceEndnote="call">{para("body",run("Endnote on tides"))}</EndnoteRange>'
out = BytesIO()
with ZipFile(out, "w") as archive:
    for path, xml in [("designmap.xml",design),("Resources/Styles.xml",styles),("Stories/Book.xml",f'<p:Story xmlns:p="{ns}"><Story Self="story">{story}</Story></p:Story>')]:
        archive.writestr(ZipInfo(path), xml.encode())
sys.stdout.buffer.write(out.getvalue())
