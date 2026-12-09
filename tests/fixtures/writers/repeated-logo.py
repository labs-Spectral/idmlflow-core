"""Two native embedded objects with distinct source identities and equal PNG content."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
from zipfile import ZipFile, ZipInfo

base = subprocess.check_output([sys.executable, str(Path(__file__).with_name("book.py"))])
png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII="
body = '<ParagraphStyleRange AppliedParagraphStyle="body"><CharacterStyleRange><Content>Archive register</Content></CharacterStyleRange><Br/></ParagraphStyleRange>'
count = int(sys.argv[1])
assert count in (0, 2)
tiff = len(sys.argv) == 3 and sys.argv[2] == "tiff"
if tiff:
    body += '''<ParagraphStyleRange AppliedParagraphStyle="body"><CharacterStyleRange><Rectangle Self="plate-frame">
    <Image Self="plate"><Link LinkResourceURI="file:/studio/Links/plate.tif"/></Image></Rectangle>
    </CharacterStyleRange><Br/></ParagraphStyleRange>'''
for i in range(count):
    body += f'''<ParagraphStyleRange AppliedParagraphStyle="body"><CharacterStyleRange><Rectangle Self="r{i}">
    <Image Self="logo{i}"><Properties><Contents>{png}</Contents></Properties>
    <Link Self="linked{i}" StoredState="Embedded" LinkResourceURI="file:/studio/logo.png"/></Image></Rectangle>
    </CharacterStyleRange><Br/></ParagraphStyleRange>'''
story = f'<p:Story xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="story">{body}</Story></p:Story>'
out = BytesIO()
with ZipFile(BytesIO(base)) as src, ZipFile(out, "w") as dst:
    for name in src.namelist():
        dst.writestr(ZipInfo(name), story.encode() if name == "Stories/Book.xml" else src.read(name))
sys.stdout.buffer.write(out.getvalue())
