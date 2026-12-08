"""Generate mixed-content IDML inputs for DocBook conversion."""
import sys
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo

root = Path(__file__).resolve().parent.parent
pkg = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
def tag(name, content='', attrs=''):
    return f'<XMLElement MarkupTag="XMLTag/{name}">{attrs}{content}</XMLElement>'
def content(text):
    return f'<Content>{text}</Content>'
def para(body):
    return '<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange FontStyle="Italic">' + body + '</CharacterStyleRange></ParagraphStyleRange>'
br = tag('br')
style = '<RootParagraphStyleGroup><ParagraphStyle Self="ParagraphStyle/Body" Name="Body"/></RootParagraphStyleGroup>'
body = para(content('soft&#xad;hyphen  : «  test ! »... https://exam') + br + content('ple.org/test rag') + br + content('next') + '<Br/>')
body += para(content('left ') + tag('phrase',content('one'),'<XMLAttribute Name="role" Value="ink"/>') + content(' ') + tag('phrase',content('two'),'<XMLAttribute Name="role" Value="ink"/>') + content(' right'))
if sys.argv[1]=='docbook-legacy-catalog':
    rules = ''.join(f'<ParagraphStyle Self="ParagraphStyle/S{i}" Name="S{i}" PointSize="11" Tracking="17"><Properties><AppliedFont type="string">{"F" * 10000}</AppliedFont></Properties></ParagraphStyle>' for i in range(10))
    style=style.replace('</RootParagraphStyleGroup>',rules+'</RootParagraphStyleGroup>')
    body=''.join(para(content('legacy')+'<Br/>').replace('ParagraphStyle/Body', f'ParagraphStyle/S{i}') for i in range(10))
if sys.argv[1]=='docbook-text-growth':
    body=para(content('«' * 5000))
if sys.argv[1]=='docbook-node-growth':
    from xml.sax.saxutils import escape
    nested='<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" xmlns="http://docbook.org/ns/docbook">' + '<para/>' * 1000 + '</m:math>'
    body=para('<MathToolsML>'+escape(nested)+'</MathToolsML>')
if sys.argv[1] in ('docbook-implicit-bindings','docbook-authored-anchor'):
    from xml.sax.saxutils import escape
    if sys.argv[1]=='docbook-implicit-bindings':
        markup=('<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" xmlns="urn:outer" xmlns:d="http://docbook.org/ns/docbook">'
                + '<d:para/>' * 1000 + '</m:math>')
    else:
        markup=('<m:math xmlns:m="http://www.w3.org/1998/Math/MathML"><m:semantics><m:annotation-xml>'
                '<d:anchor xmlns:d="http://docbook.org/ns/docbook" xml:id="authored-orphan" role="hub:endnote"/>orphan text'
                '</m:annotation-xml></m:semantics></m:math>')
    body=para('<MathToolsML>'+escape(markup)+'</MathToolsML>')
if sys.argv[1]=='docbook-scope':
    from xml.sax.saxutils import escape
    markup = ('<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" xmlns:a="urn:annotation">'
              '<a:outer xmlns="urn:outside" xmlns:d="http://docbook.org/ns/docbook" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">'
              '<phrase xmlns="http://docbook.org/ns/docbook"><a:value xsi:type="Type">inside</a:value></phrase>'
              '<d:phrase role="x">A</d:phrase><d:phrase role="x" xmlns="urn:outside">B</d:phrase>'
              '<d:phrase role="x" xmlns="urn:changed"><a:value xsi:type="Type">C</a:value></d:phrase>'
              '</a:outer></m:math>')
    body = para('<MathToolsML>' + escape(markup) + '</MathToolsML>')
if sys.argv[1]=='docbook-filtered':
    style += '<RootCharacterStyleGroup><CharacterStyle Self="CharacterStyle/A" Name="A"/></RootCharacterStyleGroup>'
    body = ('<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body">'
            '<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/A" Tracking="23"><Content>filtered</Content></CharacterStyleRange>'
            '<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/A" PointSize="11"><Content>generated</Content></CharacterStyleRange></ParagraphStyleRange>')
if sys.argv[1]=='docbook-options':
    body = para(content('soft&#xad;hyphen  : «  test ! »... 1 234  word') + tag('phrase', content('ink'), '<XMLAttribute Name="role" Value="accent"/>') + content(' right'))
elif sys.argv[1]=='docbook-lines':
    body=para(content('before\n  authored line\nend.'))
elif sys.argv[1]=='docbook-literal':
    body = para(content(r'literal \s+  spaces  kept...'))
if sys.argv[1] == 'docbook-overrides':
    def run(name,text,attributes):
        return f'<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/{name}" {attributes}><Content>{text}</Content></CharacterStyleRange>'
    style+='<RootCharacterStyleGroup><CharacterStyle Self="CharacterStyle/A" Name="A"/><CharacterStyle Self="CharacterStyle/B" Name="B"/></RootCharacterStyleGroup>'
    body=('<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body" PointSize="13">'+
          run('A','un','PointSize="11" Tracking="17"')+run('$ID/[No character style]',' ','')+
          run('B','deux','Tracking="23" PointSize="11"')+run('$ID/[No character style]',' ','')+
          run('$ID/[No character style]','! fin','')+
          '<CharacterStyleRange>'+tag('tab',content('&#9;'),'<XMLAttribute Name="role" Value="stop"/>')+'</CharacterStyleRange></ParagraphStyleRange>')
if sys.argv[1].startswith('docbook-note-') or sys.argv[1] in ('docbook-bare-note','docbook-orphan-blocks','docbook-unicode-notes','docbook-inline-body'):
    ref=root/'references'
    story=(ref/'Story.xml').read_text()
    if sys.argv[1].startswith('docbook-note-'):
        case = sys.argv[1]
        if case == 'docbook-note-many':
            long_id='n' * 9000
            story=story.replace('="body"', '="'+long_id+'"').replace('<Content>second</Content>', '<Content>second</Content>' + '<Br/><Content>unit</Content>' * 180)
        else:
            exterior = '<Endnote Self="callC" EndnoteTextRange="orphan"/>' if case == 'docbook-note-exterior' else ''
            story = story.replace('<Endnote Self="callB" EndnoteTextRange="body"/>', exterior)
            target = 'body' if case == 'docbook-note-cycle' else 'orphan'
            body = ('<ParagraphStyleRange><CharacterStyleRange><Content>first</Content><Br/>'
                    '<Content>second</Content><Endnote Self="callB" EndnoteTextRange="' + target + '"/><Br/></CharacterStyleRange></ParagraphStyleRange>')
            story = story.replace('<Content><?ACE 4?>first</Content><Br/><Content>second</Content>', body)
            if case == 'docbook-note-native-foot':
                body_foot = '<Footnote Self="inner-foot"><ParagraphStyleRange><CharacterStyleRange><Content>native nested</Content></CharacterStyleRange></ParagraphStyleRange></Footnote>'
                story=story.replace('<Endnote Self="callB" EndnoteTextRange="orphan"/>',body_foot)
            if case == 'docbook-note-closed-cycle':
                call_a='<Endnote Self="callA" EndnoteTextRange="body"/>'
                story=story.replace(call_a,'').replace('<Content>orphan</Content>', '<ParagraphStyleRange><CharacterStyleRange><Content>orphan</Content>'+call_a+'<Br/></CharacterStyleRange></ParagraphStyleRange>')

    elif sys.argv[1]=='docbook-bare-note':
        story=story.replace('EndnoteTextRange="body"','EndnoteTextRange="orphan"',1)
    elif sys.argv[1]=='docbook-inline-body':
        marker = '<EndnoteRange Self="orphan"><Content>orphan</Content></EndnoteRange>'
        assert marker in story
        story = story.replace(marker, '').replace('<Content>before</Content>', '<Content>LEFT</Content>' + marker + '<Content>RIGHT</Content>').replace('EndnoteTextRange="body"', 'EndnoteTextRange="orphan"', 1)
    elif sys.argv[1]=='docbook-unicode-notes':
        story=story.replace('before','é😀 before').replace('first</Content>','é😀第一</Content>').replace('second</Content>','第二</Content>')
    else:
        story=story.replace('<Content>orphan</Content>','<Content>orphan</Content><Br/><Content>orphan second</Content>')
    buf=BytesIO()
    with ZipFile(buf,'w') as out:
        out.writestr(ZipInfo('designmap.xml'),(ref/'Design.xml').read_bytes())
        out.writestr(ZipInfo('Stories/Story.xml'),story)
    sys.stdout.buffer.write(buf.getvalue())
    sys.exit()
buf=BytesIO()
with ZipFile(buf,'w') as out:
    for name,data in [('designmap.xml',(root/'tagging/designmap.xml').read_bytes()),('Resources/Styles.xml',f'<p:Styles xmlns:p="{pkg}">{style}</p:Styles>'),('Stories/Story.xml',f'<p:Story xmlns:p="{pkg}"><Story Self="main">{body}</Story></p:Story>')]:
        out.writestr(ZipInfo(name),data)
sys.stdout.buffer.write(buf.getvalue())
