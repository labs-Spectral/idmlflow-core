"""Build an explicit reference from the installed, version-checked Pandoc defaults."""
import io
import subprocess
import sys
from zipfile import ZipFile, ZipInfo

fmt = sys.argv[1]
assert fmt in ("docx", "odt")
assert subprocess.check_output(["pandoc", "--version"]).splitlines()[0] == b"pandoc 3.9"
base = subprocess.check_output(["pandoc", "--print-default-data-file=reference." + fmt])
out = io.BytesIO()
with ZipFile(io.BytesIO(base)) as src, ZipFile(out, "w") as dst:
    for part in src.infolist():
        data = src.read(part)
        if part.filename == "styles.xml" and fmt == "odt":
            styles = b'<style:style style:name="IDML-P-epigraph" style:family="paragraph" style:parent-style-name="Quotations"><style:paragraph-properties fo:margin-left="0.75in"/></style:style><style:style style:name="IDML-C-term" style:family="text"><style:text-properties fo:color="#275445"/></style:style>'
            data = data.replace(b"</office:styles>", styles + b"</office:styles>")
            assert styles in data
        elif part.filename == "word/styles.xml" and fmt == "docx":
            styles = b'<w:style w:type="paragraph" w:styleId="IDML-P-epigraph"><w:name w:val="IDML-P-epigraph"/><w:basedOn w:val="BlockText"/><w:pPr><w:ind w:left="1080"/></w:pPr></w:style><w:style w:type="character" w:styleId="IDML-C-term"><w:name w:val="IDML-C-term"/><w:rPr><w:color w:val="275445"/></w:rPr></w:style>'
            data = data.replace(b"</w:styles>", styles + b"</w:styles>")
            assert styles in data
        if "restart-notes" in sys.argv:
            if part.filename == "word/settings.xml":
                data = data.replace(b"<w:footnotePr>", b'<w:footnotePr><w:numStart w:val="2"/>')
                assert b'<w:numStart w:val="2"/>' in data
            if part.filename == "styles.xml":
                data = data.replace(b'text:start-numbering-at="document"', b'text:start-numbering-at="page"')
                assert b'text:start-numbering-at="page"' in data
        info = ZipInfo(part.filename)
        info.compress_type = part.compress_type
        dst.writestr(info, data)
sys.stdout.buffer.write(out.getvalue())
