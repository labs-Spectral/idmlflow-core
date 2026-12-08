"""Owned inputs for the public MathType step and the IDML module."""
import base64
import io
import sys
from struct import pack
from xml.sax.saxutils import escape, quoteattr
from zipfile import ZipFile, ZipInfo
sys.dont_write_bytecode = True
from generate import metafile, HERE


def char(text, face=3):
    return b''.join(bytes([2, 0, face + 128]) + pack('<H', ord(c)) for c in text)


def slot(contents):
    return b'\x01\0' + contents + b'\0'


def tmpl(selector, variation, *args):
    return bytes([3, 0, selector, variation, 0]) + b''.join(args) + b'\0'


def projected():
    x = slot(char('x'))
    y = slot(char('y'))
    z = slot(char('z'))
    two = slot(char('2', 8))
    empty = b'\x01\x01'
    eq = bytearray(b'\x05\x01\x00\x06\x01DSMT\0\x00')
    eq += b'\x11\x01Times New Roman\0\x11\x01Owned Font\0\x08\x02\x01'
    # 12pt default, normal font for each standard face.
    eq += bytes.fromhex('12 00 01 21 2f 00 0c') + bytes([1, 0]) * 12
    eq += bytes.fromhex('10 00 e8 03 00 00 00 00 0f 01')
    expr = char('x') + char('\u2009', 1) + char('123', 8)
    expr += char('sin', 2) + char('(', 3)
    expr += bytes.fromhex('02 04 7f 41 00 61')  # custom font, position 0x0061
    expr += bytes.fromhex('02 09 7f 7e 83 61 00 06 00 09 00')  # nudge and hat
    expr += tmpl(11, 0, x, two) + tmpl(10, 1, x, two)
    expr += tmpl(27, 1, y, empty) + char('A') + tmpl(28, 0, empty, two)
    expr += tmpl(15, 0x31, x, y, z, char('∫', 6)) + tmpl(23, 0, x, y, empty)
    for sel,op in [(16,'∑'),(17,'∏'),(18,'∐'),(19,'⋃'),(20,'⋂'),(21,'∫'),(22,'∑')]:
        expr += tmpl(sel,0x70,x,y,z,char(op,6))
    expr += tmpl(37,30,x) + tmpl(1,3,x,char('(',22),char(')',22))
    expr += tmpl(14,4,x,y) + tmpl(31,2,x) + tmpl(26,1,x,y)
    expr += bytes.fromhex('04 00 01 01') + x + y + b'\0'
    expr += bytes.fromhex('05 00 01 02 03 02 02 15 15') + x+y+z+two+b'\0'
    eq += slot(expr) + b'\0'
    return metafile(b'MathTypeUU' + pack('>H', len(eq)) + eq)


def filters():
    fonts = [('MT Extra', 0x2c), ('Symbol', 0x21), ('Webdings', 0x21), ('Wingdings', 0x21),
             ('Wingdings 2', 0x21), ('Wingdings 3', 0x21), ('Euclid Extra', 0x2c),
             ('Euclid Fraktur', 0x41), ('Euclid Math One', 0x41), ('Euclid Math Two', 0xd8)]
    eq = bytearray.fromhex('05 01 00 06 01') + b'DSMT\0\x01'
    for index, (name, position) in enumerate(fonts, 1):
        eq += bytes([17, 1]) + name.encode('ascii') + bytes([0, 8, index, 1])
    eq += bytes.fromhex('12 00 01 21 2f 00 0c') + bytes([1, 0]) * 12
    expr = bytearray()
    for index, (name, position) in enumerate(fonts):
        expr += bytes([2, 4, 127-index, 0x41, 0, position])
    expr += char('\ue901') + char('1β2',8) + char('\u2002\u2003\u2004\u2009\u200a\u200b\xa0',1)
    # A position absent from Euclid Math Two leaves a diagnostic comment at map-fonts only.
    expr += bytes([2, 4, 118, 0x41, 0, 1])
    eq += slot(expr) + bytes([0])
    return metafile(b'MathTypeUU' + pack('>H', len(eq)) + eq)


def package(wmf, variant=None):
    mml = '<m:math xmlns:m="http://www.w3.org/1998/Math/MathML"><m:mtext>A\u2009B</m:mtext></m:math>'
    style = 'AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"'
    contents = base64.b64encode(wmf).decode()
    points = ''.join(f'<PathPointType Anchor="{p}" LeftDirection="{p}" RightDirection="{p}"/>' for p in ('0 0','0 36','72 36','72 0'))
    shape = ('<Rectangle Self="formula-shape" ContentType="GraphicType" ItemTransform="1 0 0 1 0 0"><Properties>'
             f'<PathGeometry><GeometryPathType><PathPointArray>{points}</PathPointArray></GeometryPathType></PathGeometry>'
             '</Properties><Image Self="wmf-data" ImageTypeName="$ID/Windows Meta Files" ActualPpi="72 72" EffectivePpi="72 72">'
             f'<Properties><Contents>{contents}</Contents></Properties>'
             '<Link Self="formula-link" StoredState="Embedded" LinkResourceURI="file:/layout/called.wmf"/></Image></Rectangle>')
    ns = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
    story = (f'<idPkg:Story xmlns:idPkg="{ns}"><Story Self="ue7"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">'
             f'<CharacterStyleRange {style}>{shape}</CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">'
             f'<CharacterStyleRange {style} Self="mt3" MathToolsML={quoteattr(mml)}><Content> </Content></CharacterStyleRange>'
             f'<CharacterStyleRange {style} Self="mt2"><Properties><MathToolsML>{escape(mml)}</MathToolsML></Properties><Content> </Content></CharacterStyleRange>'
             '</ParagraphStyleRange></Story></idPkg:Story>').encode()
    if variant == 'uppercase':
        story = story.replace(b'called.wmf', b'called.WMF')
    elif variant == 'linked':
        story = story.replace(b'StoredState="Embedded"', b'StoredState="Normal"').replace(b'<Properties><Contents>'+contents.encode()+b'</Contents></Properties>', b'')
    elif variant == 'zones':
        extra = (f'<CharacterStyleRange {style} Self="stale" MTMathZone="z" MathToolsML="text"><Content>stale</Content></CharacterStyleRange>'
                 f'<CharacterStyleRange {style} Self="empty" MTMathZone="z" MathToolsML=""><Content>keep</Content></CharacterStyleRange>')
        story = story.replace(b'</ParagraphStyleRange></Story>', extra.encode() + b'</ParagraphStyleRange></Story>')
    elif variant == 'native':
        story = story.replace(b"<MathToolsML>" + escape(mml).encode(), b"<MathToolsML>" + mml.encode())
    buf = io.BytesIO()
    with ZipFile(buf,'w') as out:
        out.writestr(ZipInfo('designmap.xml'),f'<Document xmlns:p="{ns}"><p:Spread><Spread><TextFrame Self="frame" ParentStory="ue7" PreviousTextFrame="n" NextTextFrame="n"/></Spread></p:Spread><p:Story src="Stories/Story.xml"/></Document>')
        out.writestr(ZipInfo('Stories/Story.xml'),story)
    return buf.getvalue()


if __name__ == '__main__':
    wmf = projected()
    if len(sys.argv) == 3 and sys.argv[1]=='--variant':
        sys.stdout.buffer.write(package(wmf,variant=sys.argv[2]))
    else:
        (HERE/'filters.wmf').write_bytes(filters())
        (HERE/'called.wmf').write_bytes(wmf)
        (HERE/'math.idml').write_bytes(package(wmf))
