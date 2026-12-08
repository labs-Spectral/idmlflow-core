"""Generate a fixture with multiple roles sharing a selector."""
from io import BytesIO
import sys
from zipfile import ZipFile, ZipInfo

out = BytesIO()
with ZipFile(out, "w") as archive:
    archive.writestr(ZipInfo('designmap.xml'), '<Document xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><p:Styles src="Resources/Styles.xml"/><p:Spread><Spread><TextFrame ParentStory="ue7" PreviousTextFrame="n" NextTextFrame="n"/></Spread></p:Spread><p:Story src="Stories/Story.xml"/></Document>\n')
    archive.writestr(ZipInfo('Resources/Styles.xml'), '<p:Styles xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><RootParagraphStyleGroup Self="C11Paragraphs"><ParagraphStyle Self="ParagraphStyle/Shared" Name="Shared" ParagraphShadingOn="true" ParagraphShadingTopOffset="2" PointSize="12"/><ParagraphStyle Self="ParagraphStyle/Shared paragraph-override-1" Name="Shared paragraph-override-1" PointSize="13"/></RootParagraphStyleGroup><RootCharacterStyleGroup Self="C11Characters"><CharacterStyle Self="CharacterStyle/Ink" Name="Ink"/></RootCharacterStyleGroup></p:Styles>')
    archive.writestr(ZipInfo('Stories/Story.xml'), '<p:Story xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="ue7"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Shared" PointSize="13"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Ink"><Content>numerator-content</Content></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Ink"><Content>&#xad; tail</Content><Br/></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Shared paragraph-override-1"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Ink"><Content>second</Content></CharacterStyleRange></ParagraphStyleRange></Story></p:Story>')
sys.stdout.buffer.write(out.getvalue())
