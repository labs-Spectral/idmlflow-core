"""Deterministic authored cases for editorial selection and reusable mapping."""
from io import BytesIO
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

case = sys.argv[1]
if case not in ("editorial-selection", "editorial-unknown", "editorial-second-book", "editorial-relations"):
    raise ValueError(case)
root = Path(__file__).parent
out = BytesIO()
with ZipFile(out, "w") as archive:
    for path in ("designmap.xml", "Resources/Styles.xml", "Stories/Book.xml"):
        data = (root / Path(path).name).read_bytes()
        if case == "editorial-relations":
            if path.startswith("Stories/"):
                data = (root / "Relationships.xml").read_bytes()
            if path == "designmap.xml":
                data = data.replace(b"</Document>", b'''<Hyperlink Self="h1" Source="jump" DestinationUniqueKey="7"><Properties><Destination type="object">ParagraphDestination/target</Destination></Properties></Hyperlink>
 <HyperlinkURLDestination Self="HyperlinkURLDestination/url" DestinationUniqueKey="8" DestinationURL="https://example.test/a&#x2009;b"/>
 <Hyperlink Self="h2" Source="url" DestinationUniqueKey="8"><Properties><Destination type="object">HyperlinkURLDestination/url</Destination></Properties></Hyperlink></Document>''')
        if case == "editorial-second-book":
            data = data.replace(b'cs1', b'other1').replace(b'cs2', b'other2')
        if case == "editorial-unknown" and path.startswith("Stories/"):
            data = data.replace(b'AppliedConditions="Condition/Draft"', b'AppliedConditions="Condition/Draft Condition/Missing"')
            data = data.replace(b'<Content>mo', b'<ext:mark xmlns:ext="urn:foreign">retained</ext:mark><Content>mo', 1)
        archive.writestr(ZipInfo(path), data)
sys.stdout.buffer.write(out.getvalue())
