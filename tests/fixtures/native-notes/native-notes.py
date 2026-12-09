"""Add two native notes to the deterministic, locally owned Archive text fixture."""
from io import BytesIO
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

styles = b'<ParagraphStyle Self="foot" Name="Footnote"/>'
characters = b'<CharacterStyle Self="call" Name="Appel de note"/>'
# The tab after the source marker is literal IDML content in the first note.
def note(texts, index):
    paragraphs = []
    for i, text in enumerate(texts):
        marker = "<?ACE 4?>" if i == 0 else ""
        paragraphs.append(f'<ParagraphStyleRange AppliedParagraphStyle="foot"><CharacterStyleRange>'
                          f'<Content>{marker}{text}</Content></CharacterStyleRange><Br/></ParagraphStyleRange>')
    return (f'<CharacterStyleRange AppliedCharacterStyle="call"><Footnote Self="n{index}">'
            + "".join(paragraphs) + '</Footnote></CharacterStyleRange>')

calls = '<ParagraphStyleRange AppliedParagraphStyle="body"><CharacterStyleRange><Content>North</Content></CharacterStyleRange>'
calls += note(["\tHarbour entry."], 1)
calls += '<CharacterStyleRange><Content> South</Content></CharacterStyleRange>'
calls += note(["First bearing.", "Second bearing."], 2) + '<Br/></ParagraphStyleRange>'

out = BytesIO()
with ZipFile(Path(__file__).with_name("Archive-text.idml")) as src, ZipFile(out, "w") as dst:
    for name in src.namelist():
        content = src.read(name)
        if name == "Resources/Styles.xml":
            content = content.replace(b"</RootParagraphStyleGroup>", styles + b"</RootParagraphStyleGroup>")
            content = content.replace(b"</RootCharacterStyleGroup>", characters + b"</RootCharacterStyleGroup>")
        if name == "Stories/Book.xml":
            content = content.replace(b"</Story>", calls.encode() + b"</Story>")
        dst.writestr(ZipInfo(name), content)
sys.stdout.buffer.write(out.getvalue())
