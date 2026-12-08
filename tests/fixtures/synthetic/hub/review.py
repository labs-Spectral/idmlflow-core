"""Generate IDML packages for Hub links, notes and namespace handling."""
import sys
from io import BytesIO
from pathlib import Path
from xml.sax.saxutils import escape
from zipfile import ZipFile, ZipInfo

PACKAGING = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"
DEFAULT_STYLE = "ParagraphStyle/Body"


def paragraph(content, style=DEFAULT_STYLE):
    return (
        f'<ParagraphStyleRange AppliedParagraphStyle="{style}">'
        '<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">'
        f"{content}</CharacterStyleRange></ParagraphStyleRange>"
    )


def foreign_element(name, text):
    return (
        f'<XMLElement MarkupTag="XMLTag/ex:{name}" Self="x{name}">'
        '<XMLAttribute Name="xmlns:ex" Value="urn:review"/>'
        f"<Content>{text}</Content></XMLElement>"
    )


def link_input(extra_targets=()):
    header = ""
    for key, name in enumerate(("outer", "inner", "itemA", "itemB") + extra_targets, 700):
        header += (
            f'<HyperlinkURLDestination Self="HyperlinkURLDestination/{name}"'
            f' DestinationUniqueKey="{key}" DestinationURL="https://example.org/{name}"/>'
            f'<Hyperlink Self="h{name}" Source="{name}" DestinationUniqueKey="{key}">'
            f'<Properties><Destination type="object">HyperlinkURLDestination/{name}'
            "</Destination></Properties></Hyperlink>"
        )
    for name in ["itemA", "itemB"]:
        header += f'<HyperlinkPageItemSource Self="{name}" SourcePageItem="probe-rect"/>'
    content = (
        '<HyperlinkTextSource Self="outer"><Content>outer-before</Content>'
        '<HyperlinkTextSource Self="inner"><Content>nested</Content></HyperlinkTextSource>'
        '<Content>outer-after</Content></HyperlinkTextSource>'
        '<Rectangle Self="probe-rect" ContentType="GraphicType" ItemTransform="1 0 0 1 0 0">'
        '<Properties><Label><KeyValuePair Key="letex:altText" Value="one image"/></Label></Properties>'
        '<Image Self="im" ImageTypeName="$ID/PNG"><Link Self="img-link" StoredState="Normal" '
        'LinkResourceURI="file:Links/item.png"/></Image></Rectangle>'
    )
    return header, paragraph(content)


def numbering_input():
    styles = '<RootParagraphStyleGroup Self="C11Nested">'
    for level, picture in enumerate(["^#.&#94;t", "^1^#", "N ^1.^2^#.^t"], 1):
        styles += (
            f'<ParagraphStyle Self="ParagraphStyle/Count{level}" Name="Count{level}"'
            ' AppliedNumberingList="NumberingList/List" BulletsAndNumberingListType="NumberedList"'
            f' NumberingFormat="1, 2, 3, 4..." NumberingExpression="{picture}" NumberingLevel="{level}"'
            ' NumberingContinue="true" NumberingStartAt="1"/>'
        )
    body = "".join(
        paragraph(f"<Content>{word}</Content><Br/>", f"ParagraphStyle/Count{level}")
        for level, word in [(1, "One"), (2, "Two"), (3, "Three"), (2, "Four")]
    )
    return styles + "</RootParagraphStyleGroup>", body


case = sys.argv[1]
header = styles = story_space = ""
if case == "hub-review-notes":
    body = paragraph("<Content>main</Content>") + (
        '<EndnoteRange Self="range"><Content><![CDATA[é😀first\u2029第二]]></Content></EndnoteRange>'
    )
elif case == "hub-review-spaces":
    story_space = ' xml:space="preserve"'
    body = paragraph(
        '<Content>test</Content><FromPackageRoot> </FromPackageRoot><Strip xml:space="default"><Delimiter> </Delimiter>'
        '<Probe xml:space="preserve"><Inherited> \t </Inherited>'
        '<Reset xml:space="default"> </Reset></Probe><Nbsp>\u00a0</Nbsp></Strip>'
    )
elif case == "hub-review-foreign":
    body = paragraph(
        "<Content>start</Content>"
        + foreign_element("para", "foreign-para")
        + foreign_element("genSpan", "foreign-span")
        + "<Content>end</Content>"
    )
elif case in ["hub-review-links", "hub-field-before-link", "hub-fields-in-link"]:
    header, body = link_input(("tail",) if case == "hub-fields-in-link" else ())

    def field(value):
        math = f'<m:math xmlns:m="http://www.w3.org/1998/Math/MathML"><m:mi>{value}</m:mi></m:math>'
        return f"<MathToolsML>{escape(math)}</MathToolsML>"

    outer = '<HyperlinkTextSource Self="outer">'
    inner = '<HyperlinkTextSource Self="inner">'
    if case == "hub-field-before-link":
        body = body.replace(outer, field("x") + outer)
    elif case == "hub-fields-in-link":
        destination = '<HyperlinkTextDestination Self="marker" DestinationUniqueKey="731"/>'
        body = body.replace(inner, field("o") + destination + inner + field("i"))
        body = body.replace("<Content>nested</Content>", "<Content>nested</Content>" + field("j"))
        body = body.replace("<Content>outer-after</Content>", "<Content>outer-after</Content>" + field("p"))
        tail = '<HyperlinkTextSource Self="tail">' + field("q") + '</HyperlinkTextSource>'
        body = body.replace("</CharacterStyleRange>", tail + "</CharacterStyleRange>")

elif case == "hub-review-bindings":
    uri = "urn:unused:" + "b" * 2048
    math = (
        f'<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" xmlns:u="{uri}">'
        + "<m:mrow>" * 24 + "<m:mi>x</m:mi>" + "</m:mrow>" * 24 + "</m:math>"
    )
    body = paragraph(f"<MathToolsML>{escape(math)}</MathToolsML>")
elif case == "hub-review-numbering":
    styles, body = numbering_input()
else:
    raise ValueError(case)

story = f'<p:Story{story_space} xmlns:p="{PACKAGING}"><Story Self="ue7">{body}</Story></p:Story>'.encode()
output = BytesIO()
with ZipFile(output, "w") as target:
    template = Path(__file__).parent.parent / "tagging/designmap.xml"
    design = template.read_text().replace('ParentStory="main"', 'ParentStory="ue7"')
    target.writestr(ZipInfo("designmap.xml"), design.replace("</Document>", header + "</Document>"))
    target.writestr(ZipInfo("Resources/Styles.xml"), f'<p:Styles xmlns:p="{PACKAGING}">{styles}</p:Styles>')
    target.writestr(ZipInfo("Stories/Story.xml"), story)

sys.stdout.buffer.write(output.getvalue())
