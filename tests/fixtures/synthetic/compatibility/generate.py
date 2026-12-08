"""Emit a deterministic IDML containing only the selected, repository-authored case."""
import json
from io import BytesIO
from pathlib import Path
import sys
from xml.sax.saxutils import escape, quoteattr
from zipfile import ZipFile, ZipInfo

SYNTHETIC = Path(__file__).resolve().parent.parent
DB = "http://docbook.org/ns/docbook"
PKG = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"


def paragraph(inner):
    return ('<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body">'
            '<CharacterStyleRange>' + inner + '<Br/></CharacterStyleRange></ParagraphStyleRange>')


def content(text):
    return '<Content>' + escape(text) + '</Content>'


def url_paragraph(label, text):
    br = '<XMLElement MarkupTag="XMLTag/br"/>'
    return paragraph(content(label + ': ') + br.join(content(s) for s in text.split('|')))


def annotation(fragments):
    # MathTools carries namespaced, mixed XML through the public IDML -> Hub route.
    xml = ('<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" '
           f'xmlns:d="{DB}" xmlns:f="urn:owned:boundary" xmlns:css="http://www.w3.org/1996/css" '
           'xmlns:xlink="http://www.w3.org/1999/xlink"><m:semantics><m:annotation-xml>'
           + ''.join(f'<f:case id={quoteattr(label)}>{inner}</f:case>'
                     for label, inner in fragments.items())
           + '</m:annotation-xml></m:semantics></m:math>')
    return paragraph('<MathToolsML>' + escape(xml) + '</MathToolsML>')


def package(case):
    parts = [url_paragraph(label, text) for label, text in case.get('urls', {}).items()]
    if block := case.get('malformed'):
        parts.append(url_paragraph(block['label'], block['prefix']
                                   + block['repeat'] * block['count'] + block['suffix']))
    parts.extend(paragraph(content(label + ': ' + text))
                 for label, text in case.get('typography', {}).items())
    if fragments := case.get('annotations'):
        parts.append(annotation(fragments))
    if properties := case.get('filterProperties'):
        parts.append(annotation({name: f'<d:phrase role="Audit" css:{name}={quoteattr(value)}>'
                                       f'{name}</d:phrase>' for name, value in properties.items()}))
    parts.extend(paragraph(content(run['text'] * run['count'])) for run in case.get('textRuns', []))
    out = BytesIO()
    with ZipFile(out, 'w') as archive:
        for name, data in [
            ('designmap.xml', (SYNTHETIC / 'tagging/designmap.xml').read_bytes()),
            ('Resources/Styles.xml', f'<p:Styles xmlns:p="{PKG}"><RootParagraphStyleGroup>'
             '<ParagraphStyle Self="ParagraphStyle/Body" Name="Body"/></RootParagraphStyleGroup></p:Styles>'),
            ('Stories/Story.xml', f'<p:Story xmlns:p="{PKG}"><Story Self="main">'
             + ''.join(parts) + '</Story></p:Story>'),
        ]:
            entry = ZipInfo(name)
            entry.create_system = 3
            archive.writestr(entry, data)
    return out.getvalue()


if __name__ == '__main__':
    inputs = json.loads((SYNTHETIC.parent / 'compatibility/cases.json').read_bytes())['inputs']
    if len(sys.argv) != 2 or sys.argv[1] not in inputs:
        raise SystemExit('Expected one owned compatibility case identifier')
    sys.stdout.buffer.write(package(inputs[sys.argv[1]]))
