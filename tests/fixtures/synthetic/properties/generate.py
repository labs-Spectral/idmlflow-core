"""Generate IDML packages for property inheritance and conversion."""
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo
from io import BytesIO
from xml.etree import ElementTree as ET

root = Path(__file__).parent
styles, graphic, story = [(root / f).read_bytes() for f in ("Styles.xml", "Graphic.xml", "Story.xml")]
prefix = b'<p:%s xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">'
review = sys.argv[-1] in {"hub-property-review", "hub-property-list-budget", "hub-property-percent-domain", "hub-property-positive-inf", "hub-property-order"}
if review:
    styles = (root / "ReviewStyles.xml").read_bytes()
    story = (root / "ReviewStory.xml").read_bytes()
    if sys.argv[-1] == "hub-property-percent-domain":
        styles = styles.replace(b'HorizontalScale="&#xa0;75"', b'HorizontalScale="1e27"')
    if sys.argv[-1] == "hub-property-positive-inf":
        styles = styles.replace(b'HorizontalScale="&#xa0;75"', b'HorizontalScale="+INF"')
    if sys.argv[-1] == "hub-property-order":
        styles = (root / "OrderStyles.xml").read_bytes()
        spans = b"".join(f'<CharacterStyleRange AppliedCharacterStyle="{s.get("Self")}"><Content>{s.get("Name")}</Content></CharacterStyleRange>'.encode() for s in ET.fromstring(styles))
        story = prefix % b'Story' + b'<Story Self="ue7"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">' + spans + b'</ParagraphStyleRange></Story></p:Story>'
    if sys.argv[-1] == "hub-property-list-budget":
        styles = b'<ParagraphStyle Self="ParagraphStyle/Count" Name="Count" NumberingStartAt="' + b'2' * 50000 + b'"/>'
        para = b'<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Count" BulletsAndNumberingListType="NumberedList" NumberingLevel="1" NumberingExpression="^#." NumberingFormat="1"><CharacterStyleRange><Content>Item</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
        story = prefix % b'Story' + b'<Story Self="ue7">' + para*50 + b'</Story></p:Story>'
out = BytesIO()
with ZipFile(out, "w") as archive:
    if not (sys.argv[1] in {'hub-properties', 'hub-property-edges', 'hub-property-invalid', 'hub-property-amplification', 'hub-property-review', 'hub-property-percent-domain', 'hub-property-list-budget', 'hub-property-positive-inf', 'hub-property-order'}):
        raise ValueError("Unknown fixture")
    if sys.argv[1] == "hub-property-edges":
        styles += (root / "BoundaryStyles.xml").read_bytes()
        graphic += b'<Color Self="Color/C06U" Name="PANTONE Yellow U" Space="LAB" ColorValue="0 0 0"/><Gradient Self="Gradient/C06" Type="Linear"><GradientStop Location="90" StopColor="Color/C06U"/><GradientStop Location="10" StopColor="Color/C06RGB"/></Gradient>'
        story = story.replace(b'ParagraphStyle/$ID/NormalParagraphStyle', b'ParagraphStyle/C06Legacy')
    if sys.argv[1] == "hub-property-invalid":
        styles = styles.replace(b'PointSize="11.129"', b'PointSize="1e270"')
    if sys.argv[1] == "hub-property-amplification":
        styles = styles.replace(b'</RootCharacterStyleGroup>', b''.join(f'<CharacterStyle Name="S{i}" Self="CharacterStyle/S{i}"><Properties><BasedOn type="object">CharacterStyle/C06Base</BasedOn></Properties></CharacterStyle>'.encode() for i in range(90)) + b'</RootCharacterStyleGroup>')
        styles = styles.replace(b'AppliedFont type="string">', b'AppliedFont type="string">' + b'a' * 4000)
    design = (root.parent / 'tagging/designmap.xml').read_bytes().replace(b'ParentStory="main"', b'ParentStory="ue7"').replace(b'<p:Spread>', b'<p:Graphic src="Resources/Graphic.xml"/><p:Spread>')
    if sys.argv[1] == "hub-property-edges":
        design = design.replace(b"<p:Spread>", b'<Layer Self="L1" Name="Bottom"/><Layer Self="L2" Name="Top"/><Condition Self="Condition/Print" Visible="true"/><Condition Self="Condition/Internal" Visible="false"/><p:Spread>')
        story = story.replace(b'Hidden="true"', b'AppliedConditions="Condition/Print Condition/Internal"')
    for name, data in [('designmap.xml', design), ('Resources/Styles.xml', prefix % b'Styles' + styles + b'</p:Styles>'), ('Resources/Graphic.xml', prefix % b'Graphic' + graphic + b'</p:Graphic>'), ('Stories/Story.xml', story)]:
        archive.writestr(ZipInfo(name), data)
sys.stdout.buffer.write(out.getvalue())
