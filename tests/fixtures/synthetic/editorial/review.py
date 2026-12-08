"""Generate editorial selection, provenance and quota fixtures."""
from io import BytesIO
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

ns = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
case = sys.argv[1].removeprefix('editorial-review-')
frame = '<TextFrame Self="frame" ParentStory="story" PreviousTextFrame="n" NextTextFrame="n"/>'
shape = '<Rectangle Self="shape"><Image Self="pic"><Link LinkResourceURI="file:/image.png"/></Image></Rectangle>'
spread = frame
part = 'Stories/Book.xml'
definitions = ''
story = ''
if case in ('pageitem', 'both-ends'):
    definitions = '''<HyperlinkPageItemSource Self="pageitem" SourcePageItem="shape"/>
 <Hyperlink Self="h" Source="pageitem" DestinationUniqueKey="7"><Properties><Destination type="object">ParagraphDestination/target</Destination></Properties></Hyperlink>'''
    story = '<ParagraphStyleRange AppliedParagraphStyle="pBody"><CharacterStyleRange><ParagraphDestination Self="ParagraphDestination/target" DestinationUniqueKey="7"/><Content>target</Content>' + (shape if case == 'both-ends' else '') + '<Br/></CharacterStyleRange></ParagraphStyleRange>'
    if case == 'pageitem':
        spread += shape
elif case == 'logical-delete':
    definitions = '<Hyperlink Self="h" Source="removed-link" DestinationUniqueKey="9"><Properties><Destination type="object">ParagraphDestination/gone</Destination></Properties></Hyperlink>'
    story = '<ParagraphStyleRange><CharacterStyleRange><Content>keep&#x2029;discard</Content><HyperlinkTextSource Self="removed-link"><Content>link</Content></HyperlinkTextSource></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="pBody"><CharacterStyleRange><ParagraphDestination Self="ParagraphDestination/gone" DestinationUniqueKey="9"/><Content>named</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
elif case == 'hidden-member':
    story = '''<ParagraphStyleRange AppliedParagraphStyle="pBody" AppliedConditions="Condition/off"><CharacterStyleRange><Content>hidden</Content></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange><CharacterStyleRange><Content>neutral</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
 <ParagraphStyleRange AppliedConditions="Condition/off"><CharacterStyleRange><Content>no</Content></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="pCap"><CharacterStyleRange><Content>Cap</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'''
elif case in ('relocated-layer','relocated-unknown'):
    layer = 'off' if case == 'relocated-layer' else 'missing'
    spread += f'<Group Self="group" ItemLayer="{layer}">{shape}</Group>'
    story = '<ParagraphStyleRange><CharacterStyleRange AppliedConditions="Condition/FigureRef"><Content>image.png</Content></CharacterStyleRange></ParagraphStyleRange>'
elif case == 'caption':
    spread += shape.replace('<Image', '<XMLElement MarkupTag="XMLTag/caption"><Content>one&#x2009;two</Content><TextVariableInstance ResultText="saved&#x2009;folio"/><Br/><Content>next&#x2029;last</Content></XMLElement><Image')
elif case == 'bindings':
    story = '''<ParagraphStyleRange AppliedParagraphStyle="pCap" DropCapStyle="csNative%43ap"><CharacterStyleRange AppliedCharacterStyle="n"><Content>ABC</Content><Br/></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="n"><CharacterStyleRange AppliedCharacterStyle=""><Content>neutral</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'''
elif case == 'graphics':
    story = '<ParagraphStyleRange ParagraphShadingOn="true"><CharacterStyleRange UnderlineColor="Color/red"><Content>kept</Content><Br/></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange NumberingStartAt="3"><CharacterStyleRange><Content>number</Content></CharacterStyleRange></ParagraphStyleRange>'
elif case in ('provenance-long', 'provenance-short'):
    if case == 'provenance-long':
        part = 'Stories/' + 'b' * 1204 + '.xml'
    story = '<Content>' + '&#x2029;'.join(['x'] * 120) + '</Content>'
elif case == 'hidden-child':
    for style, visible in [('pBody', 'neutral'), ('pDrop', 'unstyled')]:
        story += f'<ParagraphStyleRange AppliedParagraphStyle="{style}"><CharacterStyleRange AppliedConditions="Condition/off"><Content>hidden</Content></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange><CharacterStyleRange><Content>{visible}</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
elif case == 'meaningful-donors':
    for donor in [shape, '<MathToolsML>field</MathToolsML>']:
        story += f'<ParagraphStyleRange AppliedParagraphStyle="pBody"><CharacterStyleRange>{donor}</CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange><CharacterStyleRange><Content>visible</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
    story += '<ParagraphStyleRange><CharacterStyleRange><Content>last</Content></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="pBody"><CharacterStyleRange><Br/></CharacterStyleRange></ParagraphStyleRange>'
elif case in ('math-link', 'math-link-bare'):
    definitions = '<Hyperlink Self="h" Source="partial-link" DestinationUniqueKey="12"><Properties><Destination type="object">ParagraphDestination/target</Destination></Properties></Hyperlink>'
    story = '<ParagraphStyleRange><HyperlinkTextSource Self="partial-link"><CharacterStyleRange AppliedCharacterStyle="cs1"><Content>discard</Content></CharacterStyleRange><CharacterStyleRange><MathToolsML>field</MathToolsML></CharacterStyleRange></HyperlinkTextSource><Br/></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="pBody"><CharacterStyleRange><ParagraphDestination Self="ParagraphDestination/target" DestinationUniqueKey="12"/><Content>target</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
    if case == 'math-link-bare':
        story = story.removeprefix('<ParagraphStyleRange>').replace('</HyperlinkTextSource><Br/></ParagraphStyleRange>', '</HyperlinkTextSource><Content>outside</Content><Br/>', 1)
elif case == 'variable-literal':
    variables = '<TextVariableInstance ResultText="a&#9;b&#x2029;c&#x2009;x"/><TextVariableInstance ResultText=""/>'
    story = f'<ParagraphStyleRange><CharacterStyleRange>{variables}<Br/></CharacterStyleRange></ParagraphStyleRange>'
    spread += shape.replace('<Image', f'<XMLElement MarkupTag="XMLTag/caption">{variables}<Br/></XMLElement><Image')
elif case == 'quota':
    story = '<ParagraphStyleRange><CharacterStyleRange><Content>' + '\u2009' * 8192 + '</Content></CharacterStyleRange></ParagraphStyleRange>'
else:
    raise ValueError(case)
design = f'<Document xmlns:p="{ns}"><Layer Self="off" Visible="false"/><Condition Self="Condition/off" Visible="false"/><Condition Self="Condition/FigureRef" Visible="true"/><p:Styles src="Resources/Styles.xml"/><p:Spread><Spread ItemTransform="0 1 -1 0 0 0">{spread}</Spread></p:Spread><p:Story src="{part}"/>{definitions}</Document>'
out = BytesIO()
with ZipFile(out, 'w') as archive:
    for path, data in [('designmap.xml', design.encode()), ('Resources/Styles.xml', Path(__file__).with_name('Styles.xml').read_bytes()), (part, f'<p:Story xmlns:p="{ns}"><Story Self="story">{story}</Story></p:Story>'.encode())]:
        archive.writestr(ZipInfo(path), data)
sys.stdout.buffer.write(out.getvalue())
