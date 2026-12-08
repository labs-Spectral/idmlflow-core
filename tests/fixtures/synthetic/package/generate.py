"""Generate the synthetic ZIP packages from in-memory parts."""
import io
from pathlib import Path
import struct
import sys
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parent


class LegacyName(ZipInfo):
    def _encodeFilenameFlags(self):
        return self.filename.encode('cp437'), self.flag_bits


class UnflaggedUtf8(ZipInfo):
    def _encodeFilenameFlags(self):
        return self.filename.encode('utf8'), self.flag_bits


class NonSeekable(io.BytesIO):
    def seek(self, *args):
        raise io.UnsupportedOperation('stream')


def generate(case):
    entries = [(ZipInfo('designmap.xml'), (ROOT / 'designmap.xml').read_bytes()),
               (ZipInfo('Stories/Story.xml'), (ROOT / 'Stories/Story.xml').read_bytes())]
    if case == 'names':
        entries.extend([(LegacyName('Links/café.txt'), b'legacy'), (ZipInfo('Links/été.txt'), b'utf8')])
    elif case == 'unflagged-utf8':
        entries.append((UnflaggedUtf8('Links/poème.txt'), b'utf8'))
    elif case == 'file-directory-conflict':
        entries.append((ZipInfo('Stories'), b'file'))
    elif case == 'backslash-directory':
        entries.append((ZipInfo('Stories\\'), b''))
    elif case == 'directory-payload':
        entries.append((ZipInfo('Media\\'), b'directory payload'))
    elif case == 'namespace-attributes':
        entries = [(ZipInfo('designmap.xml'),
                    b'<Document s:label="" s:role="" s:kind="" xmlns:s="urn:source"/>')]
    elif case == 'namespace-duplicate':
        entries = [(ZipInfo('designmap.xml'), b'<Document xmlns:s="urn:first" xmlns:s="urn:second"><s:Item/></Document>')]
    elif case == 'namespace-elements':
        entries = [(ZipInfo('designmap.xml'),
                    b'<Document xmlns:s="urn:source"><s:First/><Group xmlns:s="urn:other"><s:Child/></Group><s:Last/></Document>')]
    elif case in ('namespace-utf16', 'namespace-latin1'):
        encoding = 'UTF-16' if case == 'namespace-utf16' else 'ISO-8859-1'
        document = f'<?xml version="1.0" encoding="{encoding}"?><Document xmlns:s="urn:é"><s:Story/></Document>'
        data = (b'\xff\xfe' + document.encode('utf-16le') if case == 'namespace-utf16' else document.encode('latin1'))
        entries = [(ZipInfo('designmap.xml'), data)]
    elif case == 'duplicate':
        entries.append((ZipInfo('Stories/./Story.xml'), b'<Story/>'))
    elif case == 'traversal':
        entries.append((ZipInfo('../outside'), b''))
    elif case == 'external':
        entries[1] = (entries[1][0], b'<!DOCTYPE Story SYSTEM "urn:example:unavailable"><Story/>')
    elif case == 'missing-designmap':
        entries.pop(0)
    elif case == 'wrong-root':
        entries[0] = (entries[0][0], b'<Book/>')
    elif case not in ('basic', 'actual-expansion', 'crc', 'size', 'invalid-utf8', 'descriptors', 'local-size'):
        raise ValueError(case)
    stream = NonSeekable() if case in ('descriptors', 'local-size') else io.BytesIO()
    with ZipFile(stream, 'w') as archive:
        for info, data in entries:
            info.create_system = 3
            if info.filename == 'designmap.xml':
                info.compress_type = ZIP_DEFLATED
                # Level zero produces a literal DEFLATE block reproducibly across zlib versions.
                info._compresslevel = 0
            archive.writestr(info, data)
    data = bytearray(stream.getvalue())
    central = data.index(b'PK\x01\x02')
    if case in ('actual-expansion', 'size'):
        for offset in (22, central + 24):
            struct.pack_into('<I', data, offset, 4)
    elif case == 'local-size':
        struct.pack_into('<I', data, 22, 1)
    elif case == 'crc':
        for offset in (14, central + 16):
            struct.pack_into('<I', data, offset, 0)
    elif case == 'invalid-utf8':
        for flag, name in ((6, 30), (central + 8, central + 46)):
            struct.pack_into('<H', data, flag, 1 << 11)
            data[name] = 0xff
    return data


if __name__ == '__main__':
    sys.stdout.buffer.write(generate(sys.argv[1]))
