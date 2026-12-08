"""Generate IDML fixtures for math, tables, drawings and markup projection."""
import base64
from io import BytesIO
from pathlib import Path
import struct
import subprocess
import sys
from zipfile import ZipFile, ZipInfo

root = Path(__file__).parent
case = sys.argv[1].removeprefix("pandoc-review-")
base_case = {
    "math": "math", "table": "table", "figure": "inline-image", "tags": "tags",
    "index": "tags", "drawing": "wmf", "labelled-drawing": "wmf", "broken-equation": "wmf", "budget": "inline-image",
}[case]
raw = subprocess.check_output([sys.executable, root / "projection.py", "pandoc-projection-" + base_case])
with ZipFile(BytesIO(raw)) as archive:
    parts = {name: archive.read(name) for name in archive.namelist()}

story = "Stories/Main.xml"
styles = "Resources/Styles.xml"


def replace(part, before, after):
    assert before.encode() in parts[part]
    parts[part] = parts[part].replace(before.encode(), after.encode(), 1)


def style(category, name):
    group = f"<Root{category}StyleGroup>"
    replace(styles, group, group + f'<{category}Style Self="style{name}" Name="{name}"/>')


if case == "math":
    style("Character", "Formula")
    replace(story, "<CharacterStyleRange><Content>before", '<CharacterStyleRange AppliedCharacterStyle="styleFormula"><Content>before')
elif case in ("table", "figure"):
    style("Paragraph", "ObjectBlock")
    style("Character", "Object")
    opening = '<ParagraphStyleRange AppliedParagraphStyle="styleObjectBlock"><CharacterStyleRange AppliedCharacterStyle="styleObject">'
    if case == "table":
        replace(story, "<ParagraphStyleRange><CharacterStyleRange><Table", opening + "<Table")
    else:
        replace(story, "<ParagraphStyleRange><CharacterStyleRange><Content>left</Content>", opening)
        replace(story, "<Content>right</Content>", "")
elif case == "tags":
    style("Character", "Marked")
    repeated = '<XMLElement MarkupTag="XMLTag/word"><XMLAttribute Name="class" Value="same"/><Content>other</Content></XMLElement>'
    replace(story, "<Content>nom</Content></XMLElement>",
            '<XMLAttribute Name="id" Value="word-id"/><Content>nom</Content><CharacterStyleRange AppliedCharacterStyle="styleMarked"><Content>écrit</Content></CharacterStyleRange></XMLElement>' + repeated * 2)
elif case == "index":
    replace("designmap.xml", "<p:Styles", '<Index><Topic Self="TopicnInk" Name="Ink"/></Index><p:Styles')
    replace(story, "<Content>first</Content>", '<Content>first</Content><PageReference Self="placement" ReferencedTopic="TopicnInk"/>')
elif case in ("drawing", "labelled-drawing", "broken-equation"):
    wmf = (root.parent / "math" / "called.wmf").read_bytes()
    if case in ("drawing","labelled-drawing"):
        records = struct.pack("<IHhh", 5, 0x0214, 0, 0) + struct.pack("<IHhh", 5, 0x0213, 20, 20) + struct.pack("<IH", 3, 0)
        maximum = 5
        if case == "labelled-drawing":
            # An ordinary META_TEXTOUT record may draw this exact text.
            label = b"MathTypeUU"
            data = struct.pack("<H", len(label)) + label + struct.pack("<hh", 1, 2)
            maximum = 3 + len(data) // 2
            records = struct.pack("<IH", maximum, 0x0521) + data + records
        value = struct.pack("<HHHIHIH", 1, 9, 0x0300, (18 + len(records)) // 2, 0, maximum, 0) + records
    else:
        marker = next(m for m in [b"MathTypeUU", b"AppsMFCC\x01"] if m in wmf)
        value = wmf[:wmf.index(marker) + len(marker) + 1]
    replace(story, base64.b64encode(wmf).decode(), base64.b64encode(value).decode())
elif case == "budget":
    fragment = parts[story].decode().split('<Story Self="main">', 1)[1].split('</Story>', 1)[0]
    each = fragment.replace("../Links/small.gif", "found.gif")
    replace(story, fragment, "".join(each.replace('Self="g"', f'Self="graphic{i}"').replace('Self="glyph"', f'Self="shape{i}"') for i in range(8)))

output = BytesIO()
with ZipFile(output, "w") as archive:
    for name, value in parts.items():
        archive.writestr(ZipInfo(name), value)
sys.stdout.buffer.write(output.getvalue())
