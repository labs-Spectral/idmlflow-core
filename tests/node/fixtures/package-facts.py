"""Fingerprint every expanded member, masking only generated Office/EPUB metadata."""
from hashlib import sha256
from io import BytesIO
import json
import re
import sys
from zipfile import ZipFile

stamp = rb'\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z'
uuid = rb'urn:uuid:[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}'
fields = {
    'docProps/core.xml': [(rb'<dcterms:' + tag + rb' xsi:type="dcterms:W3CDTF">', stamp, b'<') for tag in (b'created', b'modified')],
    'meta.xml': [(tag, stamp, b'<') for tag in (b'<meta:creation-date>', b'<dc:date>')],
    'EPUB/content.opf': [(b'<dc:identifier id="epub-id-1">', uuid, b'<'), (b'<dc:date id="epub-date">', stamp, b'<'),
                         (b'<meta property="dcterms:modified">', stamp, b'<')],
    'EPUB/toc.ncx': [(b'<meta name="dtb:uid" content="', uuid, b'"')],
}

def digest(data):
    return sha256(data).hexdigest()

raw = sys.stdin.buffer.read()
if sys.argv[1] == 'markdown':
    print(json.dumps({'sha256': digest(raw)}))
else:
    with ZipFile(BytesIO(raw)) as z:
        members = {}
        for name in sorted(z.namelist()):
            assert name not in members
            data = z.read(name)
            for prefix, pattern, suffix in fields.get(name, []):
                data, count = re.subn(re.escape(prefix) + pattern + re.escape(suffix), prefix + b'[generated]' + suffix, data)
                assert count == 1, (name, prefix, count)
            members[name] = digest(data)
        facts = {'members': len(members), 'sha256': digest(json.dumps(members, sort_keys=True).encode())}
        if '--inventory' in sys.argv:
            facts['inventory'] = members
        print(json.dumps(facts))
