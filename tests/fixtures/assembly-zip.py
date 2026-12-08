"""Deterministic assembly envelopes for the SDK tests. Never extracts onto disk."""
import base64
import io
import json
import sys
import zipfile

out = io.BytesIO()
with zipfile.ZipFile(out, "w") as archive:
    archive.comment = sys.argv[1].encode() if len(sys.argv) > 1 else b""
    for name, data, *comments in json.load(sys.stdin):
        info = zipfile.ZipInfo(name, (2000, 1, 1, 0, 0, 0))
        info.comment = comments[0].encode() if comments else b""
        archive.writestr(info, base64.b64decode(data), compress_type=zipfile.ZIP_DEFLATED)
sys.stdout.buffer.write(out.getvalue())
