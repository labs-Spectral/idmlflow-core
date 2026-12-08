"""Generate owned, deterministic Windows metafiles carrying MTEF in META_ESCAPE comments."""
from pathlib import Path
from struct import pack

HERE = Path(__file__).parent


def metafile(comment):
    data = pack("<HH", 15, len(comment)) + comment + bytes(len(comment) % 2)
    words = 3 + len(data) // 2
    escape = pack("<IH", words, 0x0626) + data
    end = pack("<IH", 3, 0)
    header = pack("<HHHIHIH", 1, 9, 0x300, 9 + words + 3, 0, words, 0)
    return header + escape + end


def v3():
    # Fraction with a thin space in its numerator, plus the remaining v3 record families.
    numerator = bytes.fromhex("01 02 83 78 00 02 81 09 20 00")
    denominator = bytes.fromhex("01 02 88 32 00 00")
    fraction = bytes.fromhex("03 0e 00 00") + numerator + denominator + b"\0"
    records = (bytes.fromhex("03 01 01 03 0a 0a 01") + fraction
               + bytes.fromhex("22 83 79 00 06 09 00 00")
               + bytes.fromhex("84 81 7f 02 01 11 00")
               + bytes.fromhex("05 00 02 03 01 02 60 6c 11 11 00")
               + bytes.fromhex("07 01 02 34 12 08 81 01") + b"Owned\0"
               + bytes.fromhex("09 64 01 20 00 0b 0c 0d 0e 00 00"))
    return metafile(b"MathTypeUU" + pack(">H", len(records)) + records)


def v5():
    header = bytes.fromhex("05 01 00 06 01") + b"DSMT\0\x01"
    # Variable-length indices, RGB/CMYK, nibble-packed sizes/spaces, font definitions.
    definitions = (b"\x13Latin\0\x11\xff\x01\x02Owned\0" + bytes.fromhex(
        "08 ff 03 02 01 10 00 00 00 ff 00 e8 03 10 05 00 00 10 00 20 00 30 00")
        + b"Spot\0" + bytes.fromhex("0f ff 02 01 12 00 02 12 f3 4f 01 56 7f 02 00 01 03"))
    slot = bytes.fromhex("01 0e 80 80 34 12 20 00 30 00 01 04 11 00")
    chars = bytes.fromhex("02 05 83 61 00 61 06 00 09 00 02 30 81 1a 20 02 00 81 09 20")
    templates = bytes.fromhex("03 00 0a 00 00 01 01 00 03 00 0f 91 01 00 01 01 00")
    rest = (bytes.fromhex("04 02 02 01 01 02 33 00 01 01 00")
            + bytes.fromhex("05 00 01 02 03 01 02 09 34 01 01 01 01 00")
            + bytes.fromhex("07 01 03 34 12 09 01 60 09 65 40 00 0a 0b 0c 0d 0e")
            + bytes.fromhex("64 02 de ad 66 04") + b"T\0D\0" + b"\0\0")
    records = header + definitions + slot + chars + templates + rest
    # AppsMFCC version is a little-endian WORD followed by DWORD lengths.
    return metafile(b"AppsMFCC" + pack("<HII", 1, len(records), len(records))
                    + b"Design Science\0" + records)


if __name__ == "__main__":
    names = b"\x05\x01\x00\x06\x01DSMT\0\x01\x11\x01\xcb\xce\xcc\xe5\0\x13\xc3\xa9<&>\0\0"
    fixtures = {
        "names.wmf": metafile(b"MathTypeUU" + pack(">H", len(names)) + names),
        "records3.wmf": v3(),
        "records5.wmf": v5(),
        "upper.WMF": v3(),
        "unsupported.wmf": metafile(b"MathTypeUU" + pack(">H", 6) + bytes([4, 1, 1, 0, 0, 0])),
        # An incomplete CHAR and its missing containing END exceed even Ruby's extra slice byte.
        "truncated.wmf": metafile(b"MathTypeUU" + pack(">H", 6) + bytes([3, 1, 1, 0, 0, 2])),
    }
    for name, data in fixtures.items():
        (HERE / name).write_bytes(data)
