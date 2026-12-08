"""Build deterministic IDML cases for native external-page hyperlinks."""
from io import BytesIO
from xml.sax.saxutils import escape, quoteattr
from zipfile import ZipFile, ZipInfo
import sys


def native_destination(kind, native_id, key, **attributes):
    fields = {"Self": native_id, "DestinationUniqueKey": key, **attributes}
    serialized = " ".join(
        f"{name}={quoteattr(value)}" for name, value in fields.items() if value is not None
    )
    return f"<{kind} {serialized}/>"


def external_page(native_id, key, path="/source/Chapter Two.indd", index="0"):
    return native_destination(
        "HyperlinkExternalPageDestination", native_id, key,
        DocumentPath=path, DestinationPageIndex=index,
    )


def link(name, spelling, key, label):
    definitions.append(
        f'<Hyperlink Self="{name}-link" Source="{name}" DestinationUniqueKey="{key}">'
        f'<Properties><Destination type="object">{escape(spelling)}</Destination>'
        '</Properties></Hyperlink>'
    )
    content.append(f'<HyperlinkTextSource Self="{name}"><Content>{label}</Content></HyperlinkTextSource>')


case = sys.argv[1]
definitions = []
content = []
if case == "external-page":
    definitions.append(external_page("u1234", "42"))
    link("page", "u1234", "42", "Chapter Two")
elif case == "external-page-controls":
    definitions.extend([
        native_destination("HyperlinkURLDestination", "uurl", "43", DestinationURL="https://example.test/bare"),
        native_destination("HyperlinkURLDestination", "HyperlinkURLDestination/site", "44", DestinationURL="https://example.test/qualified"),
        external_page("urelative", "46", path="Subfolder/Chapter Three.indd", index="9007199254740991"),
        external_page("HyperlinkExternalPageDestination/windows", "47", path=r"C:\Books\Chapter Four.indd"),
        external_page("uunc", "48", path=r"\\files\library\Chapter Five.indd"),
        external_page("udrive", "49", path="C:/source/Chapter Two.indd"),
    ])
    content.append(native_destination("ParagraphDestination", "utext", "45"))
    link("bare-url", "uurl", "43", "Bare URL")
    link("qualified-url", "HyperlinkURLDestination/site", "44", "Qualified URL")
    link("bare-text", "utext", "45", "Bare text destination")
    link("relative-page", "urelative", "46", "Relative document path")
    link("windows-page", "HyperlinkExternalPageDestination/windows", "47", "Windows document path")
    link("unc-page", "uunc", "48", "UNC document path")
    link("forward-slash-drive", "udrive", "49", "Windows document path with forward slashes")
elif case in {"external-page-errors", "external-page-invalid-index"}:
    definitions.append(external_page("bad-index", "61", index="-1"))
    link("negative-index", "bad-index", "61", "Negative index")
    if case == "external-page-errors":
        definitions.extend([
            external_page("uconflict", "62"),
            external_page("uother", "63"),
            external_page("uduplicate", "64"),
            external_page("uduplicate", "65"),
            external_page("ufirst", "66"),
            external_page("usecond", "66"),
            external_page("HyperlinkURLDestination/wrong", "67"),
            external_page("unokey", None),
        ])
        link("key-conflict", "uconflict", "63", "Conflicting destination key")
        link("duplicate-self", "uduplicate", "64", "Duplicate destination identity")
        link("duplicate-key", "ufirst", "66", "Duplicate destination key")
        link("missing-target", "uabsent", "63", "Missing identity with a live key")
        link("wrong-kind", "HyperlinkURLDestination/wrong", "67", "Wrong qualified destination kind")
        link("missing-key", "unokey", "", "Missing destination key")
        for key, name, fields in [
            (68, "missing-index", {"index": None}),
            (69, "fractional-index", {"index": "0.5"}),
            (70, "unsafe-index", {"index": "9007199254740992"}),
            (71, "nondecimal-index", {"index": "+1"}),
            (72, "missing-path", {"path": None}),
            (73, "blank-path", {"path": "   "}),
            (74, "uri-path", {"path": "https://example.test/chapter.indd"}),
            (75, "control-path", {"path": "/source/Chapter\u0085Two.indd"}),
            (76, "one-letter-uri-path", {"path": "x://host/book.indd"}),
        ]:
            native_id = f"u{key}"
            definitions.append(external_page(native_id, str(key), **fields))
            link(name, native_id, key, name)
else:
    sys.exit(f"Unknown external-page case: {case}")

packaging = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"
definitions_xml = "\n  ".join(definitions)
content_xml = "\n    ".join(content)
design = f'''<Document xmlns:p="{packaging}">
  <p:Spread><Spread ItemTransform="0 1 -1 0 0 0" PageCount="1">
    <Page Self="page-one" Name="1"/>
    <TextFrame Self="frame" ParentStory="main" PreviousTextFrame="n" NextTextFrame="n"/>
  </Spread></p:Spread>
  {definitions_xml}
  <p:Story src="Stories/Story.xml"/>
</Document>'''
story = f'''<p:Story xmlns:p="{packaging}"><Story Self="main">
  <ParagraphStyleRange><CharacterStyleRange>
    {content_xml}<Br/>
  </CharacterStyleRange></ParagraphStyleRange>
</Story></p:Story>'''

out = BytesIO()
with ZipFile(out, "w") as archive:
    for name, data in [("designmap.xml", design), ("Stories/Story.xml", story)]:
        archive.writestr(ZipInfo(name), data.encode())
sys.stdout.buffer.write(out.getvalue())
