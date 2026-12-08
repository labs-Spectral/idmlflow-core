"""Generate the WMF and IDML math fixtures."""
import io
import sys
from struct import pack
from xml.sax.saxutils import escape, quoteattr
from zipfile import ZipFile, ZipInfo

sys.dont_write_bytecode = True
from generate import HERE, metafile
from projections import char, slot, tmpl


def wmf(records):
    return metafile(b"MathTypeUU" + pack(">H", len(records)) + records)


def inputs():
    v5 = bytes.fromhex("05 01 00 06 01") + b"DSMT\0\x01" + bytes.fromhex("12 00 00 00 00")
    end = bytes([0])

    def prescript(letter):
        return tmpl(27, 1, slot(char(letter)), b"\x01\x01")

    # The matrix declares two rows and two columns, but supplies one slot.
    encoding = b"\x13Owned\0"
    matrix = bytes.fromhex("05 00 01 02 03 02 02 15 15") + slot(char("x")) + end
    # V3 bullet, left alignment and fence, each followed by a hat embellishment.
    embellished = bytes.fromhex(
        "03 01 01 03 00   22 8b 8f e9 06 09 00 00   "
        "22 97 00 ef 06 09 00 00   22 96 28 00 06 09 00 00   00"
    )
    return {
        "prescripts": wmf(v5 + slot(prescript("a") + prescript("b") + char("x")) + end),
        "embellished": wmf(embellished),
        "operators": wmf(v5 + slot(char("'_`~,")) + end),
        "diagnostics": wmf(v5 + encoding + matrix + encoding + encoding + end),
    }


def story_fixture(*, case="mixed", repeat=False):
    def math(text):
        return f'<m:math xmlns:m="http://www.w3.org/1998/Math/MathML"><m:mi>{text}</m:mi></m:math>'

    def field(text):
        return f'<MathToolsML>{escape(math(text))}</MathToolsML>'

    style = 'AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"'
    body = (
        f'<CharacterStyleRange Self="s" {style}><Content>before</Content>{field("x")}'
        f'<Content>between</Content>{field("y")}<Content>after</Content></CharacterStyleRange>'
        f'<CharacterStyleRange Self="mixed" {style} MathToolsML={quoteattr(math("attr"))}>'
        f'<Properties>{field("prop")}</Properties><Content>left</Content>{field("direct")}'
        '<Content>right</Content></CharacterStyleRange>'
    )
    if case in ("equation-only", "after-break"):
        formula = escape('<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>')
        body = f"""<CharacterStyleRange Self="mt"  {style} MathToolsML='{formula}'/>"""
        if case == "after-break":
            body = (f'<CharacterStyleRange Self="mt"  {style}><Content>before</Content><Br/>'
                    f'<MathToolsML>{formula}</MathToolsML></CharacterStyleRange>')
    elif case == "field-breaks":
        body = (f'<CharacterStyleRange Self="mt" {style} MathToolsML={quoteattr(math("attr"))}>'
                f'<Properties>{field("prop")}</Properties><Content>first</Content><Br/>'
                f'{field("direct")}<Content>second</Content><Br/></CharacterStyleRange>')
    story = (
        '<p:Story xmlns:p="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">'
        '<Story Self="ue7"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">'
        f'{body}</ParagraphStyleRange></Story></p:Story>'
    )
    source = HERE / "math.idml"
    buffer = io.BytesIO()
    with ZipFile(source) as layout, ZipFile(buffer, "w") as result:
        for name in layout.namelist():
            is_story = name in ("Stories/Story_ue7.xml", "Stories/Story.xml")
            part = story if is_story else layout.read(name)
            if repeat and name == "designmap.xml":
                frame = b'<TextFrame Self="frame" ParentStory="ue7" PreviousTextFrame="n" NextTextFrame="n"/>'
                assert part.count(frame) == 1
                part = part.replace(frame, frame + frame.replace(b'Self="frame"', b'Self="second"'))
            result.writestr(ZipInfo(name), part)
    return buffer.getvalue()


if __name__ == "__main__":
    for name, data in inputs().items():
        (HERE / (name + ".wmf")).write_bytes(data)
    (HERE / "repeated-after-break.idml").write_bytes(story_fixture(case="after-break", repeat=True))
    for case in ("mixed", "equation-only", "after-break", "field-breaks"):
        (HERE / (case + ".idml")).write_bytes(story_fixture(case=case))
