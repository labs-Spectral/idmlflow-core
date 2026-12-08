"""Generate IDML table packages."""
from io import BytesIO
from zipfile import ZipFile, ZipInfo
import sys

case = sys.argv[1]
ps = 'ParagraphStyle/$ID/NormalParagraphStyle'
cs = 'CharacterStyle/$ID/[No character style]'


def span(content, extra=""):
    return f'<CharacterStyleRange AppliedCharacterStyle="{cs}" {extra}>{content}</CharacterStyleRange>'


def para(content):
    return f'<ParagraphStyleRange AppliedParagraphStyle="{ps}">{content}</ParagraphStyleRange>'


def cell(col, row, content, style="None", extra="", rows=1, cols=1):
    return (f'<Cell Self="cell-{col}-{row}" Name="{col}:{row}" RowSpan="{rows}" ColumnSpan="{cols}" '
            f'AppliedCellStyle="CellStyle/{style}" {extra}>{content}</Cell>')


def plain(text):
    return para(span(f"<Content>{text}</Content>"))


styles = ('<CellStyle Self="CellStyle/Ink" Name="Ink" TopEdgeStrokeWeight="1"/>',
          '<TableStyle Self="TableStyle/Grid" Name="Grid" BodyRegionCellStyle="CellStyle/Ink" '
          'StartRowFillCount="1" EndRowFillCount="1" SkipFirstAlternatingFillRows="0" '
          'StartRowFillColor="Color/Black" EndRowFillColor="Color/Paper" RightBorderStrokeWeight="3"/>')
destination = '<ParagraphDestination Self="ParagraphDestination/target" Name="target" DestinationUniqueKey="77"/>'
link = '<Hyperlink Self="h77" Source="source77" DestinationUniqueKey="77"><Properties><Destination type="object">ParagraphDestination/target</Destination></Properties></Hyperlink>'
condition = '<Condition Self="Condition/EpubAlternative" Name="EpubAlternative" Visible="true"/>'
cells = [
    cell(0, 0, para(span(destination+'<Content>heading</Content>')), cols=4),
    cell(0, 1, para(span('<Content>before </Content><HyperlinkTextSource Self="source77"><Content>go</Content></HyperlinkTextSource><Content> after</Content>'))
         + plain('second'), style='Ink', rows=2, cols=3, extra='RightEdgeStrokeWeight="2" RightEdgeStrokePriority="2" AppliedCellStylePriority="1"'),
    cell(3, 1, plain('east'), extra='LeftEdgeStrokeWeight="0" LeftEdgeStrokePriority="3" AppliedCellStylePriority="1"'),
    cell(3, 2, plain('south')),
    cell(0, 3, plain('third body'), cols=4),
    cell(0, 4, plain('fourth body'), cols=4),
    cell(0, 5, para(span('<Content>view.JPGmap.png</Content>', 'AppliedConditions="Condition/EpubAlternative"')), cols=4),
]
table = ('<Table Self="grid" ColumnCount="4" HeaderRowCount="1" BodyRowCount="4" FooterRowCount="1" AppliedTableStyle="TableStyle/Grid">' +
         ''.join(f'<Row Name="{i}"/>' for i in range(6)) +
         ''.join(f'<Column Name="{i}" SingleColumnWidth="{10+i}"/>' for i in range(4)) +
         ''.join(cells)+'</Table>')
if case == "tables-branches":
    nested = ('<Table Self="inner" ColumnCount="1" HeaderRowCount="0" BodyRowCount="1" FooterRowCount="0" AppliedTableStyle="TableStyle/Grid">'
              '<Row Name="0"/><Column Name="0" SingleColumnWidth="7"/>'
              + cell(0, 0, para(span('<Content>inner.png</Content>', 'AppliedConditions="Condition/EpubAlternative"'))).replace('cell-0-0', 'inner-cell') + '</Table>')
    table = table.replace(cells[0], cell(0, 0, '', cols=4))
    table = table.replace('<Content>east</Content>', destination + '<Content>east</Content>')
    table = table.replace(cells[3], cell(3, 2, '<XMLElement Self="cx" MarkupTag="XMLTag/custom">'+plain('single tag')+'</XMLElement>'))
    table = table.replace(cells[4], cell(0, 3, para(span('<Content>outer</Content>'+nested)), cols=4))
    table = table.replace(cells[5], cell(0, 4, '<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Rectangle">'+span('<Content>rectangle paragraph</Content>')+'</ParagraphStyleRange>', cols=4))
    table = table.replace('view.JPGmap.png', 'dir/über.png')
if case in {"tables-inherited-budget","tables-unapplied-budget"}:
    styles = (styles[0],styles[1].replace("CellStyle/Ink", "CellStyle/" + "q"*400000))
if case == "tables-unapplied-budget":
    table = table.replace('BodyRowCount="4"', 'BodyRowCount="0"')
if case == "tables-style-tie":
    styles = (styles[0]+'<CellStyle Self="CellStyle/Zero" Name="Zero" TopEdgeStrokeWeight="0"/>', styles[1])
    table = table.replace(cells[4], cell(0,3,plain('third body'),cols=4,extra='BottomEdgeStrokeWeight="2" BottomEdgeStrokePriority="2" AppliedCellStylePriority="1"'))
    table = table.replace(cells[5], cell(0,4,plain('fourth body'),cols=4,style='Zero',extra='TopEdgeStrokePriority="2" AppliedCellStylePriority="4"'))
if case in {"tables-style-review", "tables-style-order"}:
    styles = (styles[0].replace("Ink", "Shared").replace('TopEdgeStrokeWeight="1"', 'TopEdgeStrokeWeight="1" LeftEdgeStrokeWeight="2"'),
              styles[1].replace("Grid", "Shared").replace("Ink", "Shared").replace('RightBorderStrokeWeight="3"', 'RightBorderStrokeWeight="3" LeftBorderStrokeWeight="0" TopBorderStrokeWeight="0"'))
    table = table.replace('TableStyle/Grid"', 'TableStyle/Shared" RightBorderStrokeWeight="3"').replace('CellStyle/Ink','CellStyle/Shared')
    table = table.replace(cells[0],cells[0].replace('CellStyle/None','CellStyle/Shared'))
    table = table.replace('LeftEdgeStrokeWeight="0" LeftEdgeStrokePriority="3" AppliedCellStylePriority="1"',
                          'LeftEdgeStrokeWeight="2" LeftEdgeStrokePriority="2" AppliedCellStylePriority="4"')
    table = table.replace('view.JPGmap.png','scan.tiff')
    for label, font in [('first','Minion'),('second','Minion Pro')]:
        variant = para(span(f'<Properties><AppliedFont type="string">{font}</AppliedFont></Properties><Content>{label}.png</Content>',
                            'AppliedConditions="Condition/EpubAlternative"'))
        table += (f'<Table Self="table-{label}" ColumnCount="1" HeaderRowCount="0" BodyRowCount="1" FooterRowCount="0" AppliedTableStyle="TableStyle/Shared">'
                  '<Row Name="0"/><Column Name="0" SingleColumnWidth="9"/>'
                  + cell(0,0,variant).replace('cell-0-0','cell-'+label)+'</Table>')
if case == "tables-style-order":
    # The *second* rule supplies the zero width. Its first namesake supplies 2pt.
    styles = (styles[0].replace('LeftEdgeStrokeWeight="2"', 'LeftEdgeStrokeWeight="2" BottomEdgeStrokeWeight="0"'),
              styles[1].replace('RightBorderStrokeWeight="3"', 'RightBorderStrokeWeight="3" BottomBorderStrokeWeight="2"'))
    table = table.replace('Self="cell-0-3"', 'Self="cell-0-3" BottomEdgeStrokeWeight="2" BottomEdgeStrokePriority="2" AppliedCellStylePriority="4"')
    table = table.replace('Self="cell-0-4"', 'Self="cell-0-4" TopEdgeStrokeWeight="1" TopEdgeStrokePriority="2" AppliedCellStylePriority="1"')
if case == "tables-prior-reason":
    table = table.replace('<Table ', '<Table xmlns:q="http://transpect.io/idml2xml" q:reason="table-source" ')
    table = table.replace('<Cell ', '<Cell xmlns:q="http://transpect.io/idml2xml" q:reason="cell-source" ')
if case == "tables-caption":
    table = table.replace('<Row Name="0"/>', '<XMLElement MarkupTag="XMLTag/caption">'+plain("Table caption")+'</XMLElement><Row Name="0"/>')
if case == "tables-missing-span":
    table = table.replace('ColumnSpan="3"','')
if case == "tables-styles":
    table = table.replace("TableStyle/Grid","TableStyle/Blue Gray").replace(cells[3],cell(3,2,plain("south"),style="Ink",extra='TopEdgeStrokePriority="2" TopEdgeStrokeWeight="1" AppliedCellStylePriority="1"'))
    table = table.replace('LeftEdgeStrokeWeight="0"', 'BottomEdgeStrokePriority="3" BottomEdgeStrokeColor="Swatch/None" LeftEdgeStrokeWeight="0"')
    styles = (styles[0],styles[1].replace("Grid","Blue Gray"))
if case == "tables-no-counts":
    table = table.replace(' HeaderRowCount="1"', '')
if case == "tables-oversized-span":
    table = table.replace('RowSpan="2"', 'RowSpan="9007199254740991"')
if case == "tables-budget":
    table = table.replace('ColumnCount="4"', 'ColumnCount="9007199254740991"')
if case == "tables-overlap":
    table = table.replace('Name="3:2"', 'Name="2:2"')
if case == "tables-invalid-alt":
    table = table.replace('view.JPGmap.png', 'dir/über.png')
story = ('<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="ue7">'
         +para(span('<Content>start</Content>'+table+'<Content>end</Content>'))+'</Story></idPkg:Story>').encode()
out = BytesIO()
with ZipFile(out, "w") as archive:
    design = ('<Document xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><p:Styles>'
              + ''.join(styles) + '</p:Styles>' + condition + link +
              '<p:Spread><Spread><TextFrame Self="frame" ParentStory="ue7" PreviousTextFrame="n" NextTextFrame="n"/></Spread></p:Spread><p:Story src="Stories/Story.xml"/></Document>')
    archive.writestr(ZipInfo('designmap.xml'), design)
    archive.writestr(ZipInfo('Stories/Story.xml'), story)
sys.stdout.buffer.write(out.getvalue())
