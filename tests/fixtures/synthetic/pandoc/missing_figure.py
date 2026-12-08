"""Missing-link variants of the registered native graphic mapping fixture."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
from zipfile import ZipFile, ZipInfo

base = Path(__file__).with_name("review_projection.py")
data = subprocess.check_output([sys.executable, base, "pandoc-review-figure"])
captioned = {
    "pandoc-review-missing-figure": False,
    "pandoc-review-missing-captioned-figure": True,
}[sys.argv[1]]

output = BytesIO()
with ZipFile(BytesIO(data)) as source, ZipFile(output, "w") as destination:
    for name in source.namelist():
        part = source.read(name)
        if name == "Stories/Main.xml":
            assert part.count(b"../Links/small.gif") == 1
            part = part.replace(b"../Links/small.gif", b"../Links/lost.gif")
            if captioned:
                part = part.replace(
                    b"</Image>",
                    b"</Image><Caption><ParagraphStyleRange><CharacterStyleRange>"
                    b"<Content>Printed caption</Content>"
                    b"</CharacterStyleRange></ParagraphStyleRange></Caption>",
                )
        destination.writestr(ZipInfo(name), part)
sys.stdout.buffer.write(output.getvalue())
