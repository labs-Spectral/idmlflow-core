"""Authored native sources for the Pandoc 3.9 editorial projection."""
import base64
from io import BytesIO
import sys
from pathlib import Path
from xml.sax.saxutils import escape
from zipfile import ZipFile, ZipInfo

case = sys.argv[1]
ns = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"
mml = "http://www.w3.org/1998/Math/MathML"
paragraphs = []
characters = []
additional = {}
relations = ""


def para(style, contents, attributes=""):
    if style:
        paragraphs.append(style)
    return (f'<ParagraphStyleRange AppliedParagraphStyle="p{style}" {attributes}>'
            f'{contents}<Br/></ParagraphStyleRange>')


def run(style, text, attributes=""):
    if style:
        characters.append(style)
    return (f'<CharacterStyleRange AppliedCharacterStyle="c{style}" {attributes}>'
            f'<Content>{escape(text)}</Content></CharacterStyleRange>')


def plain(text):
    return f'<ParagraphStyleRange><CharacterStyleRange><Content>{text}</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'


frames = '<TextFrame Self="f" ParentStory="main" PreviousTextFrame="n" NextTextFrame="n"/>'
if case in ("pandoc-projection-families", "pandoc-projection-no-citation"):
    story = ""
    for level in range(1, 7):
        story += para(f"Heading{level}", f'<CharacterStyleRange><Content>Heading {level}</Content></CharacterStyleRange>', f'id="section-{level}"')
    for block, text in (("Plain","literal"),("Quote","Epigraph"),("Lines","one\u2028two"),("Code","  x\u2009y"),("Rule",""),("Role","role"),("Raw","&lt;raw/&gt;"),("Term","Tree"),("Meaning","wood"),("Meaning","hierarchy")):
        story += para(block, f'<CharacterStyleRange><Content>{text}</Content></CharacterStyleRange>')
    inline = "".join(run(name, name) for name in ("Emph","Strong","Underline","Strikeout","Superscript","Subscript","SmallCaps","Quote","Code","Role","Raw"))
    inline += run("Citation","Reference",'CitationKey="Cité-42"' if case.endswith("families") else "")
    inline += run("White"," ") + run("Soft","\n") + run("Hard","\u2028")
    story += para("Body",inline)
elif case == "pandoc-projection-math":
    frames += '<TextFrame Self="g" ParentStory="main" PreviousTextFrame="n" NextTextFrame="n"/>'
    inline=f'<MathToolsML><math xmlns="{mml}"><mi>x</mi></math></MathToolsML>'
    display=f'&lt;math xmlns=&quot;{mml}&quot; display=&quot;block&quot;&gt;&lt;mi&gt;y&lt;/mi&gt;&lt;/math&gt;'
    story=f'<ParagraphStyleRange><CharacterStyleRange><Content>before</Content>{inline}<Content>after</Content></CharacterStyleRange><Br/></ParagraphStyleRange><ParagraphStyleRange><CharacterStyleRange MathToolsML="{display}"/><Br/></ParagraphStyleRange>'
elif case == "pandoc-projection-media":
    gif=base64.b64decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
    uris=["../Links/local.gif","../Links/external.gif","amb.gif","../Links/unknown.png","../Links/layout.psd","../Links/too-big.gif"]
    additional["Links/local.gif"]=gif
    story=""
    for i,uri in enumerate(uris):
        story+=f'<ParagraphStyleRange><CharacterStyleRange><Rectangle Self="shape-{i}"><ObjectExportOption CustomAltText="alt-{i}"/><Caption><Content>caption-{i}</Content></Caption><Image Self="graphic-{i}"><Link LinkResourceURI="{uri}"/></Image></Rectangle><Br/></CharacterStyleRange></ParagraphStyleRange>'
elif case == "composed-math-link":
    story = f'<ParagraphStyleRange><CharacterStyleRange><HyperlinkTextSource Self="ratio"><MathToolsML><math xmlns="{mml}"><mi>x</mi></math></MathToolsML></HyperlinkTextSource><Br/></CharacterStyleRange></ParagraphStyleRange>'
    relations = '<HyperlinkURLDestination Self="site" DestinationUniqueKey="8" DestinationURL="https://example.test/survey"/><Hyperlink Self="link" Source="ratio" DestinationUniqueKey="8"><Properties><Destination type="object">site</Destination></Properties></Hyperlink>'
elif case in ("pandoc-projection-relations", "pandoc-policy-reviewed-media"):
    if case == "pandoc-policy-reviewed-media":
        additional["Links/small.gif"] = base64.b64decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
    story = f"""<ParagraphStyleRange><CharacterStyleRange>
    <Content>calls</Content><Endnote Self="call" EndnoteTextRange="endbody"/><Footnote Self="foot">{plain("foot text")}</Footnote>
    <HyperlinkTextSource Self="math-link"><MathToolsML><math xmlns="{mml}"><mi>x</mi></math></MathToolsML></HyperlinkTextSource>
    <Rectangle Self="pic"><Image Self="g"><Link LinkResourceURI="lost.png"/></Image></Rectangle><Br/></CharacterStyleRange></ParagraphStyleRange>
    <EndnoteRange Self="endbody" SourceEndnote="call">{plain("end text")}</EndnoteRange>"""
    if case == "pandoc-policy-reviewed-media":
        story = story.replace('LinkResourceURI="lost.png"', 'LinkResourceURI="../Links/small.gif"')
    relations = """<HyperlinkPageItemSource Self="page-source" SourcePageItem="pic"/>
    <HyperlinkURLDestination Self="HyperlinkURLDestination/site" DestinationUniqueKey="8" DestinationURL="https://example.test/étude"/>
    <Hyperlink Self="formula-link" Source="math-link" DestinationUniqueKey="8"><Properties><Destination type="object">HyperlinkURLDestination/site</Destination></Properties></Hyperlink>
    <Hyperlink Self="picture-link" Source="page-source" DestinationUniqueKey="8"><Properties><Destination type="object">HyperlinkURLDestination/site</Destination></Properties></Hyperlink>"""
elif case in ("pandoc-projection-wmf", "pandoc-projection-bad-wmf"):
    wmf=(Path(__file__).parent.parent / "math" / "called.wmf").read_bytes()
    content=base64.b64encode(wmf).decode("ascii") if case == "pandoc-projection-wmf" else "invalid!"
    story=f'<ParagraphStyleRange><CharacterStyleRange><Content>WMF</Content><Rectangle Self="equation"><WMF Self="metafile"><Properties><Contents>{content}</Contents></Properties></WMF></Rectangle><Br/></CharacterStyleRange></ParagraphStyleRange>'
elif case == "pandoc-projection-tags":
    inner='<XMLElement MarkupTag="XMLTag/word"><XMLAttribute Name="class" Value="author"/><XMLAttribute Name="lang" Value="fr"/><Content>nom</Content></XMLElement>'
    story='<XMLElement MarkupTag="XMLTag/section"><XMLAttribute Name="id" Value="partie-É"/>'+plain("first")+f'<ParagraphStyleRange><CharacterStyleRange>{inner}<Br/></CharacterStyleRange></ParagraphStyleRange></XMLElement>'
elif case.startswith("pandoc-policy-reviewed-"):
    variant = case.removeprefix("pandoc-policy-reviewed-")
    labels = {
        "deleted-url": [("https://example.test/dropped", "<Content>retained</Content>")],
        "host": [("https://bad%3Chost.example/", "<Content>retained</Content>")],
        "mail": [("mailto:user@example.test:xyz", "<Content>retained</Content>")],
        "whitespace": [("https://example.test/", "<Content> </Content><Br/><Content>\u00a0</Content>")],
        "leading-mark": [("mailto:user@%CC%81bad.example", "<Content>retained</Content>")],
        "unicode": [("mailto:user@%E0%A4%B9%E0%A4%BF%E0%A4%A8%E0%A5%8D%E0%A4%A6%E0%A5%80.example", "<Content>contact</Content>"),
                    ("mailto:user@" + "%E6%BC%A2" * 24 + ".example", "<Content>long unicode</Content>")],
        "controls": [
            ("https://%65xample.test:443/path", "<Content> earlier </Content><Br/><Content> </Content>"),
            ("mailto:reader+local@example.test", "<Content>mail</Content>"),
            ("mailto:%22a%2Cb%22@example.test", "<Content>quoted</Content>"),
            ("mailto:user@%5BIPv6:2001:db8::1%5D", "<Content>literal</Content>"),
        ],
    }[variant]
    story = ""
    for key, (url, label) in enumerate(labels):
        destination = f'<HyperlinkURLDestination Self="d{key}" DestinationUniqueKey="{key}" DestinationURL="{url}"/>'
        if variant == "deleted-url":
            story += para("Drop", f"<CharacterStyleRange>{destination}<Content>discarded</Content></CharacterStyleRange>")
        else:
            relations += destination
        story += f'<ParagraphStyleRange><CharacterStyleRange><HyperlinkTextSource Self="s{key}">{label}</HyperlinkTextSource><Br/></CharacterStyleRange></ParagraphStyleRange>'
        relations += f'<Hyperlink Self="link{key}" Source="s{key}" DestinationUniqueKey="{key}"><Properties><Destination type="object">d{key}</Destination></Properties></Hyperlink>'
elif case in ("pandoc-policy-note", "pandoc-policy-index"):
    marker = ('<Endnote Self="note" EndnoteTextRange="missing"/>' if case.endswith("-note")
              else '<PageReference Self="index" ReferencedTopic="missing"/>')
    story = f"<ParagraphStyleRange><CharacterStyleRange><Content>native</Content>{marker}<Br/></CharacterStyleRange></ParagraphStyleRange>"
elif case in ("pandoc-policy-links", "pandoc-policy-pagination", "pandoc-policy-strict"):
    # Authored sources use the IDML CrossReferenceFormat, BuildingBlock and AppliedFormat fields.
    story = ""
    def link(source, label, key, dest, attrs="", source_kind="HyperlinkTextSource"):
        global relations, story
        story += f'<ParagraphStyleRange><CharacterStyleRange><{source_kind} Self="{source}" {attrs}>{label}</{source_kind}><Br/></CharacterStyleRange></ParagraphStyleRange>'
        relations += f'<Hyperlink Self="link-{source}" Source="{source}" DestinationUniqueKey="{key}"><Properties><Destination type="object">{dest}</Destination></Properties></Hyperlink>'
    if case == "pandoc-policy-links":
        for key, url in enumerate(("https://example.test/report", "HTTP://example.test/", "mailto:a@example.test",
                                   "file:/source/Other.indd", "https://example.test/A%2eINDB?rev=4#p",
                                   "file:/tmp/readme.pdf", "https:///missing-host", "relative.pdf",
                                   "https://reader@example.test/folder%2FHidden%2eINDD#label",
                                   "https://example.test%2Fbad/path", "mailto:not-an-address",
                                   "https://example.test/view?name=Other.indd", "mailto:?to=reader@example.test",
                                   "mailto:reader@example.test/path", "mailto:reader%0D@example.test")):
            dest = f"u{key}"
            relations += f'<HyperlinkURLDestination Self="{dest}" DestinationUniqueKey="{key}" DestinationURL="{url}"/>'
            label = run("Strong", f"label{key}")
            if key == 4:
                label += "<Br/>" + run("Strong", "continued")
            link(f"s{key}", label, key, dest)
        link("missing", "<Content>missing</Content>", 80, "absent")
        relations += '<HyperlinkTextDestination Self="outside" DestinationUniqueKey="81"/>'
        link("excluded", "<Content>excluded</Content>", 81, "outside")
        story += para("Drop", '<CharacterStyleRange><HyperlinkTextDestination Self="removed" DestinationUniqueKey="82"/><Content>discarded</Content></CharacterStyleRange>')
        link("filtered", "<Content>filtered</Content>", 82, "removed")
        story += '<ParagraphStyleRange id="collision"><CharacterStyleRange><ParagraphDestination Self="collision" DestinationUniqueKey="92"/><Content>witness</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
        link("duplicate", "<Content>duplicate</Content>", 92, "collision")
        relations += '<HyperlinkPageDestination Self="page-target" DestinationUniqueKey="83" DestinationPage="page"/>'
        link("page", "<Content>page</Content>", 83, "page-target")
        link("empty", "", 0, "u0")
        link("anchor-label", '<HyperlinkTextDestination Self="empty-anchor" DestinationUniqueKey="91"/>', 0, "u0")
    if case == "pandoc-policy-strict":
        link("missing", "<Content>retained</Content>", 80, "absent")
    else:
        story += '<ParagraphStyleRange><CharacterStyleRange><ParagraphDestination Self="local" DestinationUniqueKey="84"/><Content>here</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
        link("ordinary", "<Content>chapter</Content>", 84, "local")
        relations += '<CrossReferenceFormat Self="format"><BuildingBlock BlockType="PageNumberBuildingBlock"/></CrossReferenceFormat>'
        link("source-page", "<Content>37</Content>", 84, "local", 'AppliedFormat="format"', "CrossReferenceSource")
elif case == "pandoc-projection-linked-runs":
    story='<ParagraphStyleRange><CharacterStyleRange><HyperlinkTextSource Self="one"><Content>first</Content><Content>second</Content></HyperlinkTextSource><HyperlinkTextSource Self="two"><Content>third</Content></HyperlinkTextSource><Br/></CharacterStyleRange></ParagraphStyleRange>'
    relations='<HyperlinkURLDestination Self="HyperlinkURLDestination/site" DestinationUniqueKey="9" DestinationURL="https://example.test/path"/>'
    for source in ("one","two"):
        relations+=f'<Hyperlink Self="link-{source}" Source="{source}" DestinationUniqueKey="9"><Properties><Destination type="object">HyperlinkURLDestination/site</Destination></Properties></Hyperlink>'
elif case == "pandoc-projection-inline-image":
    additional["Links/small.gif"]=base64.b64decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
    story='<ParagraphStyleRange><CharacterStyleRange><Content>left</Content><Rectangle Self="glyph"><AnchoredObjectSetting AnchoredPosition="InlinePosition"/><Image Self="g" CustomAltText="glyph"><Link LinkResourceURI="../Links/small.gif"/></Image></Rectangle><Content>right</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
elif case == "pandoc-projection-table":
    cells="".join(f'<Cell Name="{col}:{row}" ColumnSpan="{span}" RowSpan="{height}">{plain(text)}</Cell>' for col,row,span,height,text in [(0,0,2,1,"head"),(0,1,1,2,"left"),(1,1,1,1,"right"),(1,2,1,1,"below"),(0,3,2,1,"foot")])
    story=f'<ParagraphStyleRange><CharacterStyleRange><Table Self="grid" ColumnCount="2" HeaderRowCount="1" BodyRowCount="2" FooterRowCount="1"><Caption><Content>grid caption</Content></Caption>{cells}</Table><Br/></CharacterStyleRange></ParagraphStyleRange>'
else:
    raise ValueError(case)
styles=f'<p:Styles xmlns:p="{ns}"><RootParagraphStyleGroup>'+''.join(f'<ParagraphStyle Self="p{s}" Name="{s}"/>' for s in sorted(set(paragraphs)))+'</RootParagraphStyleGroup><RootCharacterStyleGroup>'+''.join(f'<CharacterStyle Self="c{s}" Name="{s}"/>' for s in sorted(set(characters)))+'</RootCharacterStyleGroup></p:Styles>'
design=f'<Document xmlns:p="{ns}"><p:Styles src="Resources/Styles.xml"/><p:Spread><Spread ItemTransform="0 1 -1 0 0 0">{frames}</Spread></p:Spread>{relations}<p:Story src="Stories/Main.xml"/></Document>'
package={"designmap.xml":design,"Resources/Styles.xml":styles,"Stories/Main.xml":f'<p:Story xmlns:p="{ns}"><Story Self="main">{story}</Story></p:Story>',**additional}
out=BytesIO()
with ZipFile(out,"w") as archive:
    for path, content in package.items():
        archive.writestr(ZipInfo(path),content)
sys.stdout.buffer.write(out.getvalue())
