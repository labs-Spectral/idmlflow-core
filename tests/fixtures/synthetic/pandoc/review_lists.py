"""Generate list continuation, nesting and heading cases."""
from io import BytesIO
from pathlib import Path
from subprocess import check_output
import sys
from zipfile import ZipFile, ZipInfo

story = "Stories/Book.xml"
cases = {
    "pandoc-list-review-family": ("structure", [
        (story, 'NumberingLevel="2"', 'NumberingLevel="2" AppliedNumberingList="NumberingList/Independent"'),
        ("designmap.xml", "<p:Styles", '<NumberingList Self="NumberingList/Independent" ContinueNumbersAcrossStories="false" ContinueNumbersAcrossDocuments="false"/><p:Styles'),
    ]),
    "pandoc-list-review-conflict": ("constituents", [
        (story, 'NumberingStartAt="4"><CharacterStyleRange><Content>second part', 'NumberingStartAt="7"><CharacterStyleRange><Content>second part'),
        (story, 'NumberingContinue="true"><CharacterStyleRange><Content>next item', 'NumberingContinue="false" NumberingStartAt="8"><CharacterStyleRange><Content>next item'),
    ]),
    "pandoc-list-review-ancestry": ("structure", [
        (story, '<ParagraphStyleRange AppliedParagraphStyle="body" ><CharacterStyleRange><Content>gap', '<ParagraphStyleRange AppliedParagraphStyle="title" BulletsAndNumberingListType="NumberedList" AppliedNumberingList="NumberingList/Book" NumberingLevel="3" NumberingFormat="1" NumberingExpression="^2.^#." NumberingContinue="false" NumberingStartAt="7"><CharacterStyleRange><Content>gap'),
        (story, 'AppliedParagraphStyle="bul" NumberingLevel="2"', 'AppliedParagraphStyle="num" NumberingLevel="2" NumberingContinue="false" NumberingStartAt="3"'),
    ]),
}

# The heading differs from the ancestor probe only in the tokens it requests.
source, ancestor_changes = cases["pandoc-list-review-ancestry"]
cases["pandoc-list-review-own-counter"] = (source, [
    *ancestor_changes,
    (story, 'NumberingExpression="^2.^#."', 'NumberingExpression="Section ^#."'),
])

source, replacements = cases[sys.argv[1]]
original = check_output([sys.executable, Path(__file__).with_name("lists.py"), "pandoc-list-" + source])
out = BytesIO()
with ZipFile(BytesIO(original)) as archive, ZipFile(out, "w") as result:
    for part in archive.namelist():
        xml = archive.read(part).decode()
        for name, old, new in replacements:
            if name == part:
                assert old in xml, (part, old)
                xml = xml.replace(old, new, 1)
        result.writestr(ZipInfo(part), xml.encode())
sys.stdout.buffer.write(out.getvalue())
