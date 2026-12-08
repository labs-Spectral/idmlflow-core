"""One ordinary mismatched close after an astral Unicode scalar."""
from io import BytesIO
import sys
from zipfile import ZipFile, ZipInfo

output = BytesIO()
with ZipFile(output, "w") as archive:
    archive.writestr(ZipInfo("designmap.xml"), "<Document>\n<a>😀</b></Document>".encode())
sys.stdout.buffer.write(output.getvalue())
