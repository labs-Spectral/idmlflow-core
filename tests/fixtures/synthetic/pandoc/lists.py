"""Generate deterministic native list fixtures for Pandoc projection."""
from io import BytesIO
import sys
from zipfile import ZipFile, ZipInfo

ns = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"
case = sys.argv[1]
family = "NumberingList/Book"
styles = f'''<p:Styles xmlns:p="{ns}"><RootParagraphStyleGroup>
 <ParagraphStyle Self="num" Name="Items" BulletsAndNumberingListType="NumberedList" NumberingFormat="1, 2, 3, 4..." NumberingExpression="^#.^t" NumberingLevel="1" AppliedNumberingList="{family}"/>
 <ParagraphStyle Self="bul" Name="Bullets" BulletsAndNumberingListType="BulletList" AppliedNumberingList="{family}" NumberingLevel="1"/>
 <ParagraphStyle Self="body" Name="Body"/><ParagraphStyle Self="title" Name="Title"/>
 </RootParagraphStyleGroup><RootCharacterStyleGroup><CharacterStyle Self="mark" Name="Counter"/></RootCharacterStyleGroup></p:Styles>'''

def para(style, text, attrs='', end=True):
    br = '<Br/>' if end else ''
    return f'<ParagraphStyleRange AppliedParagraphStyle="{style}" {attrs}><CharacterStyleRange><Content>{text}</Content>{br}</CharacterStyleRange></ParagraphStyleRange>'

start = 'NumberingContinue="false" NumberingStartAt="4"'
cont = 'NumberingContinue="true"'
native = f'BulletsAndNumberingListType="NumberedList" AppliedNumberingList="{family}" NumberingFormat="I, II" NumberingLevel="1"'
story2 = ''
if case == 'pandoc-list-structure':
    story = para('num', 'first', start, end=False) + para('body', 'within')
    story += para('bul', 'nested', 'NumberingLevel="2"') + para('num', 'second', cont)
    story += para('body', 'gap') + para('num', 'resumed', cont)
    story += para('num', 'reset', start + ' NumberingFormat="a, b" NumberingExpression="(^#)^t"')
elif case == 'pandoc-list-restarts':
    styles = styles.replace('</RootParagraphStyleGroup>', f'''<ParagraphStyle Self="nested" Name="Nested" NumberingLevel="2" NumberingStartAt="3" NumberingApplyRestartPolicy="true"><Properties><BasedOn type="object">num</BasedOn><NumberingRestartPolicies RestartPolicy="AnyPreviousLevel" LowerLevel="0" UpperLevel="0"/></Properties></ParagraphStyle></RootParagraphStyleGroup>''')
    story = para('num', 'outer', start) + para('nested', 'child', 'NumberingContinue="false"')
    story += para('num', 'next', cont) + para('nested', 'reset child', cont) + para('nested','next child',cont)
    story += para('num', 'last', cont)
    story += para('nested', 'unsupported policy', cont).replace('<CharacterStyleRange>', '<Properties><NumberingRestartPolicies RestartPolicy="Unrecognized" LowerLevel="0" UpperLevel="0"/></Properties><CharacterStyleRange>')
    story += para('title','composite known',f'{native} NumberingContinue="false" NumberingStartAt="2" NumberingExpression="^1.^#."'.replace('NumberingLevel="1"','NumberingLevel="2"'))
elif case == 'pandoc-list-defaults':
    story = para('num', 'unbound explicit native', f'{native} {start} NumberingExpression="^#."').replace('AppliedParagraphStyle="num"','')
    story += para('num', 'still native', f'{native} {cont} NumberingExpression="^#."').replace('AppliedParagraphStyle="num"','')
elif case == 'pandoc-list-containers':
    story = para('num', 'outside', start)
    story += '<ParagraphStyleRange><CharacterStyleRange><Content>host</Content><Footnote Self="fn">' + para('num', 'note', start) + '</Footnote>'
    story += '<Table Self="tbl" ColumnCount="2" HeaderRowCount="0" BodyRowCount="1" FooterRowCount="0">'
    for i in range(2):
        story += f'<Cell Name="{i}:0">' + para('num', f'cell{i}', start) + '</Cell>'
    story += '</Table><Br/></CharacterStyleRange></ParagraphStyleRange>'
    story2 = para('num', 'other story', start)
elif case == 'pandoc-list-hidden':
    story = para('num','start',start) + para('num','hidden uncertain',cont + ' AppliedConditions="Condition/off"') + para('num','dependent',cont) + para('num','reset',start)
    child = 'NumberingLevel="2" NumberingStartAt="3" NumberingApplyRestartPolicy="true"'
    story += para('num','child start',child+' NumberingContinue="false"')
    story += para('num','hidden parent',cont+' AppliedConditions="Condition/off"')
    story += para('num','uncertain child restart',child+' '+cont).replace('<CharacterStyleRange>', '<Properties><NumberingRestartPolicies RestartPolicy="AnyPreviousLevel"/></Properties><CharacterStyleRange>')
elif case == 'pandoc-list-uncertain-level':
    story = para('num', 'known', start) + para('num', 'unknown level', cont + ' NumberingLevel="?"')
    story += para('num', 'still unknown', cont) + para('num', 'new start', start) + para('num', 'qualified', cont)
    story += para('body', 'missing level', native.replace('NumberingLevel="1"','')+' '+start+' NumberingExpression="^#."')
elif case == 'pandoc-list-constituents':
    styles = styles.replace('</RootParagraphStyleGroup>','<ParagraphStyle Self="other" Name="Other"><Properties><BasedOn type="object">num</BasedOn></Properties></ParagraphStyle></RootParagraphStyleGroup>')
    story = para('num', 'first part', start,end=False) + para('other', 'second part', start)
    story += para('num', 'next item',cont)
elif case == 'pandoc-list-labels':
    story = para('title', 'Title', f'{native} {start} NumberingExpression="Chapter ^#.^t" NumberingCharacterStyle="mark"')
    story += para('body', 'body', f'{native} {cont} NumberingExpression="^#)^t"')
    story += para('body', '• typed', 'BulletsAndNumberingListType="BulletList"')
    story += para('num', 'composite', f'{cont} NumberingExpression="Part ^#:"')
elif case == 'pandoc-list-uncertain':
    story = para('num', '17. typed', cont) + para('num', 'dependent', cont)
    story += para('num', 'known', start) + para('num', 'again', cont)
    story += para('num', 'missing parent', 'NumberingLevel="3" ' + start)
    story += para('num', 'unknown format', start + ' NumberingFormat="wild"')
    story += para('title', 'unknown level', f'{native} {start} NumberingExpression="^2.^#"')
else:
    raise ValueError(case)
across_books = 'true' if case == 'pandoc-list-uncertain' else 'false'
frames = '<TextFrame Self="first" ParentStory="one" PreviousTextFrame="n" NextTextFrame="n"/>'
stories = f'<Story Self="one">{story}</Story>'
if story2:
    frames += '<TextFrame Self="second" ParentStory="two" PreviousTextFrame="n" NextTextFrame="n"/>'
    stories += f'<Story Self="two">{story2}</Story>'
design = f'<Document xmlns:p="{ns}"><NumberingList Self="{family}" ContinueNumbersAcrossStories="false" ContinueNumbersAcrossDocuments="{across_books}"/><p:Styles src="Resources/Styles.xml"/><p:Spread><Spread ItemTransform="0 1 -1 0 0 0">{frames}</Spread></p:Spread><p:Story src="Stories/Book.xml"/></Document>'
if case == 'pandoc-list-hidden':
    design = design.replace('<NumberingList','<Condition Self="Condition/off" Visible="false"/><NumberingList',1)
out = BytesIO()
with ZipFile(out, 'w') as archive:
    for name, xml in [('designmap.xml', design), ('Resources/Styles.xml', styles), ('Stories/Book.xml', f'<p:Story xmlns:p="{ns}">{stories}</p:Story>')]:
        archive.writestr(ZipInfo(name), xml.encode())
sys.stdout.buffer.write(out.getvalue())
