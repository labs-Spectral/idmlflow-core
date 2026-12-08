"""Derive compiled operator membership from the 2010 W3C dictionary (UTF-8)."""
import hashlib
import re
from html.parser import HTMLParser
from pathlib import Path
import sys


class DictionaryParser(HTMLParser):
    def __init__(self):
        super().__init__()
        self.in_dictionary = False
        self.in_body = False
        self.rows = []
        self.row = None
        self.cell = None

    def handle_starttag(self, tag, attrs):
        if tag == "table" and dict(attrs).get("class") == "sortable":
            self.in_dictionary = True
        if tag == "tbody" and self.in_dictionary:
            self.in_body = True
        if tag == "tr" and self.in_body:
            self.row = []
        if tag in ("th", "td") and self.row is not None:
            self.cell = []

    def handle_data(self, data):
        if self.cell is not None:
            self.cell.append(data)

    def handle_endtag(self, tag):
        if tag in ("th", "td") and self.cell is not None:
            self.row.append("".join(self.cell))
            self.cell = None
        if tag == "tr" and self.row is not None:
            self.rows.append(self.row)
            self.row = None
        if tag == "tbody" and self.in_dictionary:
            self.in_body = False
        if tag == "table" and self.in_dictionary:
            self.in_dictionary = False


REFERENCES = re.compile(r"&(\#[xX][0-9A-Fa-f]+|\#[0-9]+|amp|lt|gt|quot|apos);")
NAMED = {"amp": "&", "lt": "<", "gt": ">", "quot": '"', "apos": "'"}


def decode_reference(match):
    token = match[1]
    if token.startswith(("#x", "#X")):
        return chr(int(token[2:], 16))
    if token.startswith("#"):
        return chr(int(token[1:], 10))
    return NAMED[token]


data = Path(sys.argv[1]).read_bytes()
if hashlib.sha256(data).hexdigest() != "ff7bc7725713886429174860b5f57f5dfb1db0acc89a935ec95224fcbc346494":
    raise ValueError("expected W3C Recommendation 2010-10-21 Appendix C")
dictionary = DictionaryParser()
dictionary.feed(data.decode())
characters = set()
for spelling, glyph, *rest in dictionary.rows:
    char = REFERENCES.sub(decode_reference, spelling)
    if char != glyph:
        raise ValueError("character and glyph columns disagree")
    if len(char) == 1 and char not in {",", "\u22ef"}:
        characters.add(char)
if len(dictionary.rows) != 1085 or len(characters) != 1027:
    raise ValueError("unexpected operator repertoire")
result = "".join(char + "\n" for char in sorted(characters))
base = Path(__file__).resolve().parents[1] / "rust/crates/core/data/fontmaps"
if characters != set((base / "operators.txt").read_text().splitlines()):
    raise ValueError("operator membership differs from compatibility corpus")
sys.stdout.buffer.write(result.encode("utf-8"))
