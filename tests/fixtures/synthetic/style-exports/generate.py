"""Owned source fixture for the expert style export and mapping audit."""
import sys
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo

if sys.argv[1:] != ["expert-style-exports"]:
    raise SystemExit("Expected expert-style-exports")
root = Path(__file__).resolve().parent.parent
pkg = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"
styles = """<RootParagraphStyleGroup>
<ParagraphStyle Self="ParagraphStyle/Body10" Name="Body10" PointSize="12"/>
<ParagraphStyleGroup Self="Fiction" Name="Fiction"><ParagraphStyle Self="ParagraphStyle/Body2" Name="Body2" PointSize="10"><Properties><AppliedFont type="string">Source Serif 4</AppliedFont></Properties></ParagraphStyle></ParagraphStyleGroup>
</RootParagraphStyleGroup>
<RootCharacterStyleGroup>
<CharacterStyle Self="CharacterStyle/Accent10" Name="Accent10"/>
<CharacterStyle Self="CharacterStyle/Accent2" Name="Accent2"/>
</RootCharacterStyleGroup>"""
story = """<Story Self="main">
<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body10" PointSize="13">
<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Accent10" PointSize="11" Tracking="17"><Content>first</Content></CharacterStyleRange>
</ParagraphStyleRange>
<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body2" PointSize="13">
<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Accent2" Tracking="23" PointSize="11"><Content>second</Content></CharacterStyleRange>
<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Accent2" Tracking="35"><Content>filtered</Content></CharacterStyleRange>
</ParagraphStyleRange></Story>"""
buf = BytesIO()
with ZipFile(buf, "w") as out:
    out.writestr(ZipInfo("designmap.xml"), (root / "tagging/designmap.xml").read_bytes())
    out.writestr(ZipInfo("Resources/Styles.xml"), f'<p:Styles xmlns:p="{pkg}">{styles}</p:Styles>')
    out.writestr(ZipInfo("Stories/Story.xml"), f'<p:Story xmlns:p="{pkg}">{story}</p:Story>')
sys.stdout.buffer.write(buf.getvalue())
