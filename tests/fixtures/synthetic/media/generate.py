"""Generate IDML packages containing linked and embedded media."""
import base64
import io
import json
from pathlib import Path
import sys
import zlib
from zipfile import ZipFile, ZipInfo

png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII='
# Verify every PNG chunk and the actual single gray/alpha scanline in the owned input.
pixel = base64.b64decode(png, validate=True)
offset = 8
while offset < len(pixel):
    size = int.from_bytes(pixel[offset:offset+4], 'big')
    chunk = pixel[offset+4:offset+8+size]
    assert zlib.crc32(chunk) == int.from_bytes(pixel[offset+8+size:offset+12+size], 'big')
    if chunk[:4] == b'IDAT':
        assert len(zlib.decompress(chunk[4:])) == 3
    offset += size + 12
points = ''.join(f'<PathPointType Anchor="{p}" LeftDirection="{p}" RightDirection="{p}"/>'
                 for p in ['0 0', '0 36', '72 36', '72 0'])
geometry = '<PathGeometry><GeometryPathType><PathPointArray>'+points+'</PathPointArray></GeometryPathType></PathGeometry>'


def shape(name, kind, uri, embedded=False, label=None, contents=None):
    labels = ''
    if label:
        labels = ('<Label><KeyValuePair Key="px:bildFileName" Value="other.jpg"/>'
                  f'<KeyValuePair Key="letex:fileName" Value="{label}"/>'
                  '<KeyValuePair Key="letex:altText" Value="Labeled photo"/></Label>')
    data = f'<Properties><Contents>{contents}</Contents></Properties>' if contents else ''
    return (f'<Rectangle Self="{name}" ContentType="GraphicType" ItemTransform="1 0 0 1 0 0">'
            f'<Properties>{geometry}{labels}</Properties>'
            f'<{kind} Self="asset-{name}" ImageTypeName="$ID/{kind}" ActualPpi="144 72" EffectivePpi="72 72" CustomAltText="Native&#13;alt">'
            f'{data}<Link Self="link-{name}" StoredState="{"Embedded" if embedded else "Normal"}" LinkResourceURI="{uri}"/>'
            f'</{kind}></Rectangle>')


items = [
    shape('photo', 'Image', 'file:/studio/Links/a/photo.png', label='renamed.jpg'),
    shape('homonym', 'Image', 'file:/old/photo.png'),
    shape('unique', 'Image', 'file:/old/unique.gif'),
    shape('missing', 'Image', 'file:/old/absent.jpg'),
    shape('original', 'Image', 'Links/scan.tif', label='scan.png'),
    shape('embedded', 'Image', 'file:/studio/pixel.png', True, contents=png),
    shape('duplicate', 'Image', 'file:/studio/pixel.png', True, contents=png),
    shape('pdf', 'PDF', 'file:/studio/pages.pdf', True, contents='JVBERg=='),
]
if sys.argv[1] == 'media-review':
    items = [
        shape('windows-c','Image','file:C:/studio/Links/maps/photo.png'),
        shape('windows-slash','Image','file:/C:/studio/Links/maps/photo.png'),
        shape('windows-three','Image','file:///C:/studio/Links/maps/photo.png'),
        shape('bare','Image','bare.png'),
        shape('local','Image','local.png'),
        shape('external-noext','Image','Links/extensionless'),
        shape('embedded-noext','Image','file:/studio/embedded-noext',True,contents=png),
        '<Rectangle Self="caption-only" ContentType="GraphicType"><XMLElement MarkupTag="XMLTag/caption">'
        '<Content>Caption from the author</Content></XMLElement></Rectangle>',
    ]
if sys.argv[1] in {'media-formats','media-format-boundaries'}:
    formats = json.loads(Path(__file__).with_name('formats.json').read_text())
    items = [shape('valid-'+ext,'Image','file:/studio/valid.'+ext,True,contents=f['base64'])
             for ext,f in formats.items()]
    bad_png = bytearray(pixel)
    bad_png[24:29] = bytes([1,6,1,1,3])
    bad_png[29:33] = zlib.crc32(bad_png[12:29]).to_bytes(4,'big')
    # None of these envelopes has a legal image frame.
    bad_jpeg = bytes.fromhex('ffd8ffda0000ffd9')
    bad_gif = b'GIF89a'+bytes.fromhex('01000100800000')+b',forgedblocks;'
    bad_webp = b'RIFF'+(23).to_bytes(4,'little')+b'WEBPVP8X'+(1000).to_bytes(4,'little')+bytes(11)
    for ext, data in [('png',bad_png),('jpeg',bad_jpeg),('gif',bad_gif),('webp',bad_webp)]:
        items.append(shape('invalid-'+ext,'Image','file:/studio/bad.'+ext,True,
                           contents=base64.b64encode(data).decode()))
    if sys.argv[1] == 'media-format-boundaries':
        def chunk(kind, data):
            return len(data).to_bytes(4,'big') + kind + data + zlib.crc32(kind+data).to_bytes(4,'big')
        def riff_chunk(kind,data):
            return kind+len(data).to_bytes(4,'little')+data+(b'\0' if len(data)%2 else b'')
        # An empty initial IDAT still starts the contiguous IDAT sequence.
        split_png=pixel[:33]+chunk(b'IDAT',b'')+chunk(b'tEXt',b'A\0B')+pixel[33:]
        real_gif=base64.b64decode(formats['gif']['base64'])
        wrong_app=real_gif[:19]+b'\x21\xff\x0c'+b'wrong app id'+b'\x00'+real_gif[19:]
        real_jpeg=base64.b64decode(formats['jpeg']['base64'])
        pos=real_jpeg.index(bytes.fromhex('ffdb004300'))
        dqt=real_jpeg[pos+5:pos+69]
        wide_quant=real_jpeg[:pos]+bytes.fromhex('ffdb008310')+b''.join(bytes([0,b]) for b in dqt)+real_jpeg[pos+69:]
        real_vp8=base64.b64decode(formats['webp']['base64'])[12:]
        # Two-by-two VP8X, but only one of four mandatory uncompressed alpha samples.
        stream=b'WEBP'+riff_chunk(b'VP8X',bytes.fromhex('10000000010000010000'))+riff_chunk(b'ALPH',b'\x00\x80')+real_vp8
        short_alpha=b'RIFF'+len(stream).to_bytes(4,'little')+stream
        items=[shape('invalid-'+k,'Image','file:/studio/bad.'+k,True,contents=base64.b64encode(v).decode())
               for k,v in [('png',split_png),('gif',wrong_app),('jpeg',wide_quant),('webp',short_alpha)]]
if sys.argv[1] == 'media-variants':
    variants = json.loads(Path(__file__).with_name('variants.json').read_text())
    items = []
    for name in ['extended-still', 'animated-png', 'animated-webp']:
        fixture = variants[name]
        uri = 'Links/'+name+'.'+fixture['extension']
        items += [shape(name+'-linked','Image',uri),
                  shape(name+'-embedded','Image',uri,True,contents=fixture['base64'])]
    # Each mutation still contains the original feature signature.
    for name in ['extended-still','animated-png','animated-webp']:
        fixture = variants[name]
        corrupt = bytearray(base64.b64decode(fixture['base64']))
        if name == 'extended-still':
            corrupt[-1] = 7  # odd unknown chunk's padding
        elif name == 'animated-png':
            corrupt[-1] ^= 0xff  # IEND CRC after the animation control chunks
        else:
            at = corrupt.index(b'ANMF')
            corrupt[at+4:at+8] = (len(corrupt)+1).to_bytes(4,'little')
        items.append(shape('invalid-'+name,'Image','Links/invalid-'+name+'.'+fixture['extension'],
                           True,contents=base64.b64encode(corrupt).decode()))
    # The profile chunk is required before the color-corrected frame.
    still = bytearray(base64.b64decode(variants['extended-still']['base64']))
    still[20] |= 32
    still += b'ICCP' + (4).to_bytes(4,'little') + b'prof'
    still[4:8] = (len(still)-8).to_bytes(4,'little')
    items.append(shape('invalid-color-order','Image','Links/invalid-color.webp',True,contents=base64.b64encode(still).decode()))
    # Keep APNG frame numbering, chunk CRCs and frame count intact, with a truncated zlib header.
    anim = base64.b64decode(variants['animated-png']['base64'])
    typ = anim.index(b'fdAT')
    size = int.from_bytes(anim[typ-4:typ], 'big')
    data = anim[typ:typ+9]
    frame = anim[:typ-4] + (5).to_bytes(4,'big') + data + zlib.crc32(data).to_bytes(4,'big') + anim[typ+8+size:]
    items.append(shape('invalid-frame-data','Image','Links/invalid-fdat.png',True,contents=base64.b64encode(frame).decode()))
if sys.argv[1] == 'media-apng-order':
    name = 'animated-png-frame-first'
    fixture = json.loads(Path(__file__).with_name('variants.json').read_text())[name]
    uri = 'Links/' + name + '.png'
    items = [shape(name+'-linked', 'Image', uri),
             shape(name+'-embedded', 'Image', uri, True, contents=fixture['base64'])]
    png_bytes = base64.b64decode(fixture['base64'], validate=True)
    chunks = []
    offset = 8
    while offset < len(png_bytes):
        end = offset + 12 + int.from_bytes(png_bytes[offset:offset+4], 'big')
        chunks.append(png_bytes[offset:end])
        offset = end
    assert [c[4:8] for c in chunks] == [b'IHDR', b'fcTL', b'acTL', b'IDAT', b'fcTL', b'fdAT', b'IEND']
    header, first, control, image, second, frame, end = chunks
    for case, altered in [
        ('missing-actl', [header, first, image, end]),
        ('late-actl', [header, first, image, control, second, frame, end]),
        ('duplicate-actl', [header, first, control, control, image, second, frame, end]),
        ('missing-fctl', [header, first, control, image, frame, end]),
        ('duplicate-fctl', [header, first, control, second, image, frame, end]),
    ]:
        encoded = base64.b64encode(png_bytes[:8] + b''.join(altered)).decode()
        items.append(shape(case, 'Image', 'Links/'+case+'.png', True, contents=encoded))
if sys.argv[1] == 'media-unknown':
    items = [shape('encoded','PDF','Links/preview.png'),shape('legacy','PICT','Links/preview.png'),
             '<Rectangle Self="void" ContentType="GraphicType"><Caption><Content>Printed caption</Content></Caption></Rectangle>',
             '<Rectangle Self="container" ContentType="GraphicType">'+shape('child','Image','file:/studio/pixel.png',True,contents=png)+'</Rectangle>']
if sys.argv[1] == 'media-paths':
    items = [shape(name, 'Image', uri) for name, uri in [
        ('relative', '../Links/maps/a%20b.png'),
        ('absolute', 'file:C:/publisher/Links/maps/a%20b.png'),
        ('remote', 'https://example.invalid/unique.gif'),
        ('escape', '../../unique.gif'),
        ('conflict', 'Links/pixel.png'),
    ]]
if sys.argv[1] == 'media-geometry-and-identities':
    items = [shape('shape', 'Image', 'file:/studio/pixel.png', True, contents=png),
             shape('shape', 'Image', 'file:/studio/pixel.png', True, contents='b3RoZXI='),
             shape('shape_2', 'Image', 'file:/studio/pixel.png', True, contents='b3RoZXI=')]
    items[0] = items[0].replace('Anchor="0 0"', 'Anchor="4 0"').replace('Anchor="72 36"', 'Anchor="-4 36"')
if sys.argv[1] == 'media-collisions':
    items[6] = shape('duplicate', 'Image', 'file:/studio/pixel.png', True, contents='b3RoZXI=')
    items.append(shape('unsafe-label','Image','file:/other/pixel.png',True,label='../../other.png',contents=png))
if sys.argv[1] == 'media-branches':
    items.extend([
        shape('package', 'Image', 'Links/pixel.png'),
        shape('wmf', 'WMF', 'file:/old/math.wmf', True, contents='AQID'),
        shape('broken', 'Image', 'file:/old/broken.png', True, contents='%%%'),
    ])
pkg = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
story = (f'<idPkg:Story xmlns:idPkg="{pkg}"><Story Self="ue7">'
         '<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">'
         '<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">'
         '<Content>Before</Content>'+''.join(items)+'<Content>After</Content>'
         '</CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>').encode()
buf = io.BytesIO()
with ZipFile(buf, 'w') as out:
    design = (f'<Document xmlns:p="{pkg}"><p:Spread><Spread>'
              '<TextFrame Self="frame" ParentStory="ue7" PreviousTextFrame="n" NextTextFrame="n"/>'
              '</Spread></p:Spread><p:Story src="Stories/Story.xml"/></Document>')
    out.writestr(ZipInfo('designmap.xml'), design)
    out.writestr(ZipInfo('Stories/Story.xml'), story)
    if sys.argv[1] in {'media-branches', 'media-paths'}:
        out.writestr(ZipInfo('Links/pixel.png'), base64.b64decode(png))
sys.stdout.buffer.write(buf.getvalue())
