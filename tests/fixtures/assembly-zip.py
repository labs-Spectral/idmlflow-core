"""Deterministic assembly envelopes for the SDK tests. Never extracts onto disk."""
import base64
import io
import json
import struct
import sys
import zipfile
import zlib

class RawNameInfo(zipfile.ZipInfo):
    """Write the exact filename bytes and EFS bit in both ZIP headers."""

    def _encodeFilenameFlags(self):
        return self.raw_name, self.flag_bits | (0x800 if self.efs else 0)


out = io.BytesIO()
with zipfile.ZipFile(out, "w") as archive:
    archive.comment = sys.argv[1].encode() if len(sys.argv) > 1 else b""
    for name, data, *comments in json.load(sys.stdin):
        if isinstance(name, str):
            info = zipfile.ZipInfo(name, (2000, 1, 1, 0, 0, 0))
        else:
            info = RawNameInfo(f"raw-name-{len(archive.filelist)}", (2000, 1, 1, 0, 0, 0))
            info.raw_name = base64.b64decode(name["raw"])
            info.efs = name.get("efs", False)
            if "mode" in name:
                info.create_system = 3
                info.external_attr = name["mode"] << 16
            if "unicodePath" in name:
                field = struct.pack(
                    "<BI", name.get("unicodeVersion", 1),
                    zlib.crc32(info.raw_name) ^ name.get("unicodeCrcFlip", 0),
                ) + base64.b64decode(name["unicodePath"])
                info.extra = struct.pack("<HH", 0x7075, len(field)) + field
        info.comment = comments[0].encode() if comments else b""
        archive.writestr(info, base64.b64decode(data), compress_type=zipfile.ZIP_DEFLATED)
sys.stdout.buffer.write(out.getvalue())
