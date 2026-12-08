"""Generate deterministic IDML packages for XML tagging."""
from io import BytesIO
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

root = Path(__file__).parent
if sys.argv[1] not in ("ancestry", "empty-tagged", "selections", "mixed-nested", "review", "named-nested", "embedded-tags", "tagging-boundaries", "amplified-tags", "destination-boundaries"):
    raise ValueError(sys.argv[1])
out = BytesIO()
with ZipFile(out, 'w') as archive:
    for path in ('designmap.xml', 'Resources/Styles.xml', 'Stories/Story.xml'):
        data = (root / Path(path).name).read_bytes()
        if sys.argv[1] == "selections" and path == "designmap.xml":
            data = data.replace(b"<p:Spread>", b'<Layer Self="layer" Name="Layout"/><p:Spread>').replace(b"<TextFrame ", b'<TextFrame ItemLayer="layer" ')
        if sys.argv[1] == "ancestry" and path.startswith("Stories/"):
            data = (root / "Ancestry.xml").read_bytes()
        if sys.argv[1] == "selections" and path.startswith("Stories/"):
            data = (root / "Selections.xml").read_bytes()
            for name, content in [("empty-result", '<TextVariableInstance ResultText=""/>'), ("only-feff", "<Content>&#xfeff;</Content>")]:
                tagged = "".join(f'<XMLElement MarkupTag="XMLTag/{name}"><XMLAttribute Name="aid:pstyle" Value="{style}"/><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Original"><Content>{style}</Content></CharacterStyleRange></XMLElement>' for style in ("One", "Two"))
                paragraph = f'<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Original">{content}</CharacterStyleRange>{tagged}<CharacterStyleRange><Br/></CharacterStyleRange></ParagraphStyleRange>'
                data = data.replace(b"</Story>", paragraph.encode() + b"</Story>")
        if sys.argv[1] == "empty-tagged" and path == "designmap.xml":
            data = b'<Document/>'
        if sys.argv[1] == "mixed-nested" and path.startswith("Stories/"):
            data = (root / "Review.xml").read_bytes().replace(b"ParagraphStyle/Other", b"ParagraphStyle/Child")
        if sys.argv[1] == "review":
            if path.startswith("Stories/"):
                data = (root / "Review.xml").read_bytes()
            if path == "designmap.xml":
                data = data.replace(b"</Document>", (root / "ReviewStory.xml").read_bytes().strip() + b"</Document>")
        if sys.argv[1] == "destination-boundaries":
            if path.startswith("Stories/"):
                data = b'<p:Story xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="main"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange AppliedConditions="Condition/StoryRef"><Content>unresolved-marker</Content></CharacterStyleRange><CharacterStyleRange><Content>before</Content><ParagraphDestination Self="start"><Properties><Label><KeyValuePair Key="px:Foot2EndnoteHyperlink"/></Label></Properties></ParagraphDestination><Content>after</Content></CharacterStyleRange></ParagraphStyleRange></Story></p:Story>'
            if path == "designmap.xml":
                data = data.replace(b"</Document>", b'<XmlStory Self="map"><XMLElement MarkupTag="XMLTag/book"><XMLElement XMLContent="main" MarkupTag="XMLTag/ref"/></XMLElement></XmlStory></Document>')
        if sys.argv[1] == "tagging-boundaries" and path.startswith('Stories/'):
            data = (root / 'Boundaries.xml').read_bytes()
        if sys.argv[1] == "amplified-tags" and path.startswith('Stories/'):
            data = ('<p:Story xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="main"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><XMLElement MarkupTag="XMLTag/p"><XMLAttribute Name="aid:pstyle" Value="Body"/><XMLAttribute Name="payload" Value="' + 'a' * 2000 + '"/><CharacterStyleRange><Content>' + 'x&#8233;' * 50 + 'z</Content></CharacterStyleRange></XMLElement></ParagraphStyleRange></Story></p:Story>').encode()
        if sys.argv[1] == "embedded-tags":
            if path.startswith('Stories/'):
                data = (root / 'Embedded.xml').read_bytes()
            elif path == 'designmap.xml':
                data = data.replace(b'</Document>', b'<XmlStory Self="bom"><XMLElement MarkupTag="XMLTag/remove"><Content>&#xfeff;</Content></XMLElement></XmlStory><XmlStory Self="mixed"><XMLElement MarkupTag="XMLTag/keep"><Content>x&#xfeff;</Content></XMLElement></XmlStory><p:BackingStory><XmlStory Self="back"><XMLElement XMLContent="im" MarkupTag="XMLTag/plate"/></XmlStory></p:BackingStory></Document>').replace(b'</Spread>', b'<Rectangle Self="box"><Image Self="im"/></Rectangle></Spread>')
        archive.writestr(ZipInfo(path), data)
sys.stdout.buffer.write(out.getvalue())
