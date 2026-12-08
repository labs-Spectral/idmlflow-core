"""Generate the owned, deterministic resolution fixtures."""
from io import BytesIO
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

root = Path(__file__).resolve().parent
geometry = ('<Properties><PathGeometry><GeometryPathType><PathPointArray>'
            + ''.join(f'<PathPointType Anchor="{p}"/>' for p in ('0 0', '0 5', '10 5', '10 0'))
            + '</PathPointArray></GeometryPathType></PathGeometry></Properties>')
design = (root / 'designmap.xml').read_text().replace('GEOMETRY', geometry)
book = (root / 'Book.xml').read_text()
case = sys.argv[1]
if case == 'ambiguous-story-id':
    book = book.replace('<Story Self="unused">', '<Story Self="unused"><HiddenText AppliedConditions="Condition/StoryID"><Content>key</Content></HiddenText>')
elif case == 'split-figure-ref':
    book = book.replace('<Content>plate.png</Content>', '<Content>plate.</Content><Content>png</Content><Br/><Content>missing.tif</Content>')
elif case == 'relations-geometry':
    design = design.replace('PageCount="1"', 'PageCount="2"').replace('<TextFrame Self="origin"', '''
      <Page Self="pg2" Name="ii" GeometricBounds="0 0 200 100" ItemTransform="1 0 0 1 100 -100"/>
      <TextFrame Self="rotated" ParentStory="placed" PreviousTextFrame="n" NextTextFrame="n" ItemTransform="0 1 -1 0 110 12">GEOMETRY</TextFrame>
      <Group Self="combo" ItemTransform="1 0 0 1 0 0"><Rectangle Self="combo-figure" ItemTransform="1 0 0 1 10 0">GEOMETRY<Image><Link LinkResourceURI="file:/Links/drawn.svg"/></Image></Rectangle></Group>
      <TextFrame Self="origin"'''.replace('GEOMETRY', geometry))
    design = design.replace('<Content>Not a root', '<XMLElement XMLContent="figure"/><Content>Not a root')
    book = book.replace('<Story Self="unused">', '<Story Self="placed"><PageReference Self="index-entry"/><CharacterStyleRange AppliedConditions="Condition/StoryRef"><Content>drawn</Content></CharacterStyleRange></Story><Story Self="unused">')
elif case == 'wide-figure-ref':
    book = book.replace('<Content>plate.png</Content>', '<Content>' + ' '.join(['plate.png'] * 700) + '</Content>')
elif case in ('repeat-figure-hosts', 'cyclic-figure'):
    marker = '<CharacterStyleRange AppliedConditions="Condition/FigureRef"><Content>plate.png</Content></CharacterStyleRange>'
    book = book.replace(marker, marker.replace('<CharacterStyleRange ', '<CharacterStyleRange Self="first-host" ')).replace('<Story Self="upper"/>', '<Story Self="upper">' + marker.replace('<CharacterStyleRange ', '<CharacterStyleRange Self="second-host" ') + '</Story>')
    if case == 'cyclic-figure':
        design = design.replace('<Image><Link LinkResourceURI="file:/Links/plate.png"/>', marker + '<Image><Link LinkResourceURI="file:/Links/plate.png"/>')
elif case == 'kombiref-precedence':
    def shape(identity, media, label=False):
        data = (f'<KeyValuePair Key="letex:fileName" Value="{media}"/>' if label else
                ''.join(f'<Link LinkResourceURI="file:/Links/{f}.png"/>' for f in media.split('+')))
        return f'<Rectangle Self="{identity}" ItemTransform="1 0 0 1 10 10">{geometry}<Image>{data}</Image></Rectangle>'
    objects = shape('early-joined', 'drawnpiece') + shape('standalone-drawn', 'drawn') + shape('only-label', 'outline.png', True) + shape('early-label', 'image.png', True) + shape('late-linked', 'image') + shape('label-solo', 'solo.png', True) + shape('uri-solo', 'solo')
    objects += '<Group Self="decoy" ItemTransform="1 0 0 1 0 0"><Properties><Label><KeyValuePair Key="letex:fileName" Value="drawn.png"/></Label></Properties></Group>'
    objects += '<Group Self="uri-group" ItemTransform="1 0 0 1 0 0">' + shape('group-child', 'drawn+piece') + f'<TextFrame Self="caption-frame" ParentStory="caption" PreviousTextFrame="n" ItemTransform="1 0 0 1 10 20">{geometry}</TextFrame></Group>'
    objects += '<Group Self="label-group" ItemTransform="1 0 0 1 0 0">' + shape('labeled-child','solo.png',True) + '</Group>'
    design = design.replace('<TextFrame Self="origin"', objects+'<TextFrame Self="origin"')
    book = book.replace('<Story Self="unused">','<Story Self="caption"><Content>Caption</Content></Story><Story Self="unused">')
    refs = ''.join(f'<CharacterStyleRange Self="host-{token}" AppliedConditions="Condition/StoryRef"><Content>{token}</Content></CharacterStyleRange>' for token in ('drawnpiece','solo','drawn','outline','image'))
    book = book.replace('<Content> Opening </Content>', refs + '<Content> Opening </Content>')
elif case in ('self-story-ref','conventional-story-ref'):
    if case == 'self-story-ref':
        marker = '<CharacterStyleRange Self="self-marker" AppliedConditions="Condition/StoryRef"><Content>own</Content></CharacterStyleRange>'
        book = book.replace('<Content> Opening </Content>', '<HiddenText AppliedConditions="Condition/StoryID"><Content>own</Content></HiddenText>'+marker)
    else:
        book = book.replace('<Content> Opening </Content>', '<TextFrame Self="inline" ParentStory="anchored" PreviousTextFrame="n"/><Content> Opening </Content>')
        design = design.replace('ParentStory="anchored"','ParentStory="unused"')
elif case == 'decimal-group':
    design = design.replace('1 0 0 1 0 20','1 0 0 1 10 1.149').replace('1 0 0 1 1 10','1 0 0 1 0 1.15')
elif case == 'shared-geometry-work':
    design = design.replace('BindingLocation="0" ItemTransform="1 0 0 1 0 0"', 'BindingLocation="0" ItemTransform="1 0 0 1 0 0'+' ' * 48000+'"')
    frames = ''.join(f'<TextFrame Self="extra-{i}" ParentStory="main" ItemTransform="1 0 0 1 10 0">{geometry}</TextFrame>' for i in range(20))
    design = design.replace('</Spread>',frames+'</Spread>')
elif case != 'ordered-stories':
    raise ValueError(case)
out = BytesIO()
with ZipFile(out, 'w') as archive:
    for name, data in [('designmap.xml', design), ('Stories/Book.xml', book),
                       ('Stories/Unlisted.xml', '<Story Self="stray"/>')]:
        archive.writestr(ZipInfo(name), data.encode())
sys.stdout.buffer.write(out.getvalue())
