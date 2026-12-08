"""Generate multiword style roles and Unicode decimal cases."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
from zipfile import ZipFile

root = Path(__file__).resolve().parent
case = sys.argv[1]
if case in ("expert-style-multiword-legacy", "expert-style-multiword-override"):
    generator, base = root.parent / "hub/generate.py", "hub-final"
    substitutions = [(b"Shared", b"Shared Name")]
elif case == "expert-style-unicode-decimals":
    generator, base = root / "generate.py", "expert-style-exports"
    substitutions = [(b"Body2", "Body２".encode()), (b"Body10", "Body１０".encode())]
else:
    raise SystemExit(f"Unknown style-export case: {case}")

owned_source = subprocess.check_output([sys.executable, generator, base])
output = BytesIO()
with ZipFile(BytesIO(owned_source)) as source, ZipFile(output, "w") as target:
    for info in source.infolist():
        data = source.read(info)
        for old, new in substitutions:
            data = data.replace(old, new)
        if case == "expert-style-multiword-override":
            if info.filename == "Stories/Story.xml":
                style = b'AppliedParagraphStyle="ParagraphStyle/Shared Name"'
                assert data.count(style) == 2
                data = data.replace(style, style + b' PointSize="13"', 1)
            if info.filename == "Resources/Styles.xml":
                data = data.replace(b'Name="Shared Name"', b'Name="Display Name"')
        target.writestr(info, data)
sys.stdout.buffer.write(output.getvalue())
