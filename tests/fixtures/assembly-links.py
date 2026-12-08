"""Scoped relative links in the owned media fixture used by the SDK integration test."""
import io
import sys
from zipfile import ZipFile

output = io.BytesIO()
with ZipFile(io.BytesIO(sys.stdin.buffer.read())) as src, ZipFile(output, 'w') as dst:
    for info in src.infolist():
        content = src.read(info)
        if info.filename == 'Stories/Story.xml':
            for old, new in [
                (b'file:/old/unique.gif', b'../../Shared/unique.gif'),
                (b'file:/old/photo.png', b'../../common.png'),
                (b'file:/old/absent.jpg', b'../../../../outside.jpg'),
            ]:
                assert content.count(old) == 1
                content = content.replace(old, new)
        dst.writestr(info, content)
sys.stdout.buffer.write(output.getvalue())
