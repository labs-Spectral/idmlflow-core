"""Generate IDML packages for Hub style and whitespace handling."""
from io import BytesIO
from pathlib import Path
from sys import argv, stdout
from zipfile import ZipFile, ZipInfo

root = Path(__file__).parent
styles = b'''<RootParagraphStyleGroup Self="C11Paragraphs"><ParagraphStyle Self="ParagraphStyle/Shared" Name="Shared" ParagraphShadingOn="true" ParagraphShadingTopOffset="2" PointSize="12"/></RootParagraphStyleGroup><RootCharacterStyleGroup Self="C11Characters"><CharacterStyle Self="CharacterStyle/Shared" Name="Shared"/></RootCharacterStyleGroup>'''
ranges = b'''<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Shared"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Shared" Position="OTNumerator"><Content>numerator-content</Content></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Shared"><Content>&#xad; tail</Content><Br/></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Shared"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Shared"><Content>second</Content></CharacterStyleRange></ParagraphStyleRange>'''
prefix = b'<p:%s xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">'
story = prefix % b'Story' + b'<Story Self="ue7">' + ranges + b'</Story></p:Story>'
if argv[1] == 'hub-spacing':
    styles = styles.replace(b' PointSize="12"', b' SameParaStyleSpacing="7" PointSize="12"')
if argv[1] == 'hub-annotation':
    from xml.sax.saxutils import escape
    markup = '<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" xmlns:a="urn:annotation" xmlns:k="urn:kind"><m:semantics><m:mtext xml:space="preserve">  \t  </m:mtext><!--comment--><?source exact?><a:value kind="k:term">  foreign  </a:value></m:semantics></m:math>'
    story=prefix % b'Story'+b'<Story Self="ue7"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Shared"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Shared"><Content>start </Content><MathToolsML>'+escape(markup).encode()+b'</MathToolsML><Content> end</Content></CharacterStyleRange></ParagraphStyleRange></Story></p:Story>'
if len(argv)>2:
    if argv[2]=='shading':
        styles=styles.replace(b'CharacterStyle/Shared" Name="Shared"',b'CharacterStyle/Ink" Name="Ink"')
        story=story.replace(b'CharacterStyle/Shared',b'CharacterStyle/Ink')
    elif argv[2]=='numbering':
        styles=b'<RootParagraphStyleGroup Self="C11Paragraphs"><ParagraphStyle Self="ParagraphStyle/Count" Name="Count" AppliedNumberingList="NumberingList/List" BulletsAndNumberingListType="NumberedList" NumberingFormat="I, II" NumberingExpression="^#.&#94;t" NumberingLevel="1" NumberingContinue="true" NumberingStartAt="1"/></RootParagraphStyleGroup>'
        para=b'<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Count"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>%s</Content><Br/></CharacterStyleRange></ParagraphStyleRange>'
        story=prefix % b'Story' + b'<Story Self="ue7">' + (para%b'First')+(para%b'Second')+b'</Story></p:Story>'
    elif argv[2]=='collision':
        styles=styles.replace(b' ParagraphShadingOn="true" ParagraphShadingTopOffset="2"',b'')
    else:
        raise ValueError(argv[2])
    # The R001 branch is exercised separately, keeping these two positive comparisons exact.
    story=story.replace(b' Position="OTNumerator"',b'')
out = BytesIO()
with ZipFile(out, 'w') as z:
    if not (argv[1] in ('hub-final', 'hub-annotation', 'hub-spacing')):
        raise ValueError("Unknown fixture")
    design = (root.parent / 'tagging/designmap.xml').read_bytes().replace(b'ParentStory="main"', b'ParentStory="ue7"')
    for name, data in [('designmap.xml', design), ('Resources/Styles.xml',prefix % b'Styles'+styles+b'</p:Styles>'), ('Stories/Story.xml', story)]:
        z.writestr(ZipInfo(name), data)
stdout.buffer.write(out.getvalue())
