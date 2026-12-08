"""Generate the source-style fixtures."""
import io
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parent
STYLES = 'Resources/Styles.xml'
STORY = 'Stories/Récit.xml'


def generate(case):
    parts = {p: (ROOT / p).read_bytes() for p in ('designmap.xml', STYLES, STORY)}
    if case == 'style-cycle':
        old = b'<ext:Leading>native extension</ext:Leading>'
        parts[STYLES] = parts[STYLES].replace(old, old + b'<BasedOn type="object">ParagraphStyle/second</BasedOn>')
    elif case == 'style-alias-cycle':
        parts[STYLES] = parts[STYLES].replace(b'>ParagraphStyle/homonym</BasedOn>', b'>ParagraphStyle/%68omonym</BasedOn>')
    elif case == 'style-ambiguous':
        parts[STYLES] = parts[STYLES].replace(b'<ParagraphStyle Self="ParagraphStyle/third" Name="A_B"/>',
            b'<ParagraphStyle Self="ParagraphStyle/third" Name="A_B"><Properties><BasedOn type="string">A B</BasedOn></Properties></ParagraphStyle>')
    elif case == 'style-wide':
        members = ''.join(f'<ParagraphStyle Self="p{i}" Name="Paragraph {i}"/>' for i in range(40))
        namespace = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
        parts[STYLES] = (f'<pkg:Styles xmlns:pkg="{namespace}">'
                         f'<ParagraphStyleGroup Name="{"G" * 1536}">{members}</ParagraphStyleGroup>'
                         f'</pkg:Styles>').encode()
    elif case == 'style-inherited-wide':
        children = ''.join(
            f'<ParagraphStyle Self="child{i}" Name="Child {i}"><Properties>'
            f'<BasedOn type="object">base</BasedOn></Properties></ParagraphStyle>'
            for i in range(12)
        )
        namespace = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
        parts[STYLES] = (f'<pkg:Styles xmlns:pkg="{namespace}">'
                         f'<ParagraphStyle Self="base" Name="Base" FillColor="{"C" * 1800}"/>'
                         f'{children}</pkg:Styles>').encode()
    elif case == 'style-collision-wide':
        namespace = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
        members = ''.join(f'<ParagraphStyle Self="p{i}" Name="Same"/>' for i in range(33))
        parts = {
            'designmap.xml': f'<Document xmlns:pkg="{namespace}"><pkg:Styles src="{STYLES}"/></Document>'.encode(),
            STYLES: (f'<pkg:Styles xmlns:pkg="{namespace}">'
                     f'<ParagraphStyle Self="{"P" * 1500}" Name="Same"/>{members}</pkg:Styles>').encode(),
        }
    elif case in ('compound-wide-base', 'compound-wide-inclusion'):
        namespace = 'http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging'
        parts = {'designmap.xml': f'<Document xmlns:pkg="{namespace}"><pkg:Story src="Stories/Branch0.xml"/></Document>'.encode()}
        for i in range(5):
            identity = f' Self="{"I" * 1200}"' if i == 4 and case == 'compound-wide-inclusion' else ''
            include = f'<pkg:Story src="Branch{i + 1}.xml"{identity}/>'
            parts[f'Stories/Branch{i}.xml'] = f'<pkg:Story xmlns:pkg="{namespace}">{include}{include}</pkg:Story>'.encode()
        base = f' xml:base="{"b" * 1200}/"' if case == 'compound-wide-base' else ''
        parts['Stories/Branch5.xml'] = f'<pkg:Story xmlns:pkg="{namespace}"{base}/>'.encode()
    elif case == 'compound-descendant-base':
        parts[STORY] = parts[STORY].replace(
            b'<Story Self="s1">',
            b'<Story Self="s1" xml:base="sub/"><pkg:Story src="Nested.xml"/>',
        )
        parts['Stories/sub/Nested.xml'] = b'<Story Self="nested"/>'
    elif case == 'compound-missing':
        del parts[STORY]
    elif case == 'compound-escape':
        parts['designmap.xml'] = parts['designmap.xml'].replace(b'Stories/R%C3%A9cit.xml', b'%2e%2e/outside.xml')
    elif case != 'source-styles':
        raise ValueError(case)
    out = io.BytesIO()
    with ZipFile(out, 'w') as archive:
        for part, data in parts.items():
            archive.writestr(ZipInfo(part), data)
    return out.getvalue()


if __name__ == '__main__':
    sys.stdout.buffer.write(generate(sys.argv[1]))
