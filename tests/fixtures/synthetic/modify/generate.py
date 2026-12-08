"""Small IDML with an explicit package inclusion base and an opaque linked payload."""
import io
import sys
from zipfile import ZipFile, ZipInfo

assert sys.argv[1] == 'modify-package'
parts = {
    "mimetype": b"application/vnd.adobe.indesign-idml-package",
    "designmap.xml": b'''<?aid name="Document" product="fixture"?><Document xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Image xml:base="Links/"><Link Self="based" LinkResourceURI="picture.bin"/></Image><p:Spread><Spread ItemTransform="0 1 -1 0 0 0"><TextFrame Self="box" ParentStory="book" PreviousTextFrame="n" NextTextFrame="n"/></Spread></p:Spread><p:Story xml:base="Stories/" src="Book.xml"/></Document>''',
    "Stories/Book.xml": b'''<p:Story xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="book"><ParagraphStyleRange><CharacterStyleRange><Content>Hello</Content></CharacterStyleRange></ParagraphStyleRange><Image><Link Self="link" LinkResourceURI="../Links/picture.bin"/></Image><!--keep--></Story></p:Story>''',
    "Stories/Other.xml": b'<p:Story xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="other"/></p:Story>',
    "Links/picture.bin": bytes(range(256)),
    "META-INF/container.xml": b'<container/>',
    "Scripts/opaque.jsx": b'throw Error("never executed")',
}
out = io.BytesIO()
with ZipFile(out, "w") as archive:
    for name, payload in parts.items():
        archive.writestr(ZipInfo(name), payload)
sys.stdout.buffer.write(out.getvalue())
