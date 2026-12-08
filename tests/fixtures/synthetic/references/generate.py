"""Build reference-resolution cases from the synthetic XML."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo
import sys

root = Path(__file__).parent
case = sys.argv[1]
design = (root / "Design.xml").read_bytes()
story = (root / "Story.xml").read_bytes()
if case in {"reference-review", "reference-style-budget"}:
    begin = design.index(b"<Index>")
    end = design.index(b"</Index>") + len(b"</Index>")
    design = design[:begin] + (root / "ReviewIndex.xml").read_bytes() + design[end:]
    design = design.replace(b'NextTextFrame="n"',b'NextTextFrame="chain"').replace(b'</Spread>',b'<TextFrame Self="chain" ParentStory="main" PreviousTextFrame="frame" NextTextFrame="n"/></Spread>')
    story = story.replace(b'<PageReference Self="placement" ReferencedTopic="TopicnArtTopicnInkTopicn"/>',(root / "ReviewContent.xml").read_bytes())
    story = story.replace(b'</p:Story>',b'<Story Self="unselected"><PageReference Self="excluded" ReferencedTopic="TopicnHidden"/></Story></p:Story>')
    story = story.replace(b'<Content>foot one</Content><Br/><Content>foot two</Content>',b'<Oval Self="art-oval"/><Table Self="nested-table"><Cell><Br/></Cell></Table></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange><CharacterStyleRange><Polygon Self="art-polygon"/>')
    if case == "reference-style-budget":
        design = design.replace(b'<p:Spread>', b'<p:Styles><RootCharacterStyleGroup><CharacterStyle Self="CharacterStyle/Override" FontStyle="' + b'x'*720000 + b' Bold Italic"/></RootCharacterStyleGroup></p:Styles><p:Spread>')
        story = story.replace(b'<Content>Z</Content>', b''.join(f'<PageReference Self="p{i}" ReferencedTopic="TopicnInk" PageNumberStyleOverride="CharacterStyle/Override"/>'.encode() for i in range(130)))
elif case == "reference-marker-conditions":
    design = design.replace(design[design.index(b"<Index>"):design.index(b"</Index>")+8], (root / "ReviewIndex.xml").read_bytes())
    design = design.replace(b'NextTextFrame="n"',b'NextTextFrame="chain"').replace(b'</Spread>',b'<TextFrame Self="chain" ParentStory="main" PreviousTextFrame="frame" NextTextFrame="n"/></Spread>')
    story = story.replace(b'<PageReference Self="placement" ReferencedTopic="TopicnArtTopicnInkTopicn"/>',(root / "MarkerConditions.xml").read_bytes())
    extra = (b'<HiddenText Self="same" xmlns:c="urn:c07" c:AppliedConditions="Condition/PageEndnote"><CharacterStyleRange><Content>folio_43</Content></CharacterStyleRange></HiddenText>'
             b'<HiddenText Self="own-first" AppliedConditions="Condition/PageStart"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" AppliedConditions="Condition/PageEnd"><Content>folio_99</Content></CharacterStyleRange></HiddenText>'
             b'<HiddenText Self="last"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" AppliedConditions="Condition/PageEnd"><Content>folio_43</Content></CharacterStyleRange></HiddenText>')
    story = story.replace(b'<Content>before</Content>', b'<Content>before</Content>'+extra)
elif case == "reference-embedded-range":
    story = story.replace(b'</Story>', b'<XMLElement Self="custom-range" MarkupTag="XMLTag/EndnoteRange"><XMLAttribute Name="reader" Value="editor"/><Footnote><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange><Content>preserved child</Content></CharacterStyleRange></ParagraphStyleRange></Footnote></XMLElement><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange><Br/></CharacterStyleRange></ParagraphStyleRange></Story>')
elif case == "reference-pagination-groups":
    design = design.replace(design[design.index(b"<Index>"):design.index(b"</Index>")+8], b'<Index><Topic Self="TopicnA" Name="A"/><Topic Self="TopicnUnplaced" Name="Unplaced"/></Index>')
    story = story.replace(b'<PageReference Self="placement" ReferencedTopic="TopicnArtTopicnInkTopicn"/>',b'<PageReference Self="a" ReferencedTopic="TopicnA"/><HyperlinkURLDestination Self="end" DestinationURL="endpage_55"/><PageReference Self="b" ReferencedTopic="TopicnA"/><HyperlinkURLDestination Self="end2" DestinationURL="endpage_88"/>')
elif case == "reference-note-receivers":
    story = story.replace(b'<EndnoteRange Self="orphan"><Content>orphan</Content>', b'<EndnoteRange Self="orphan"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange><Content>orphan</Content></CharacterStyleRange></ParagraphStyleRange>')
elif case == "reference-errors":
    design = design.replace(b"C:\\A B\\autre.indd", b"InDesign ClipboardScrap copy").replace(b'Key="7"', b'Key="8"')
    story = story.replace(b'EndnoteTextRange="body"', b'EndnoteTextRange="gone"', 1)
elif case == "reference-duplicates":
    anchor = b'<ParagraphDestination Self="duplicate" DestinationUniqueKey="7"/>'
    story = story.replace(b'<CrossReferenceSource', anchor + b'<CrossReferenceSource')
elif case == "reference-cycle":
    design = design.replace(b'ReferencedTopic="TopicnArtTopicnInkTopicn"', b'ReferencedTopic="TopicnColor"')
elif case == "reference-details":
    foot = b'<Footnote Self="foot">'
    story = story.replace(foot, b'<XMLElement Self="super" MarkupTag="XMLTag/superscript">' + foot).replace(b'</Footnote>', b'</Footnote></XMLElement>', 1)
    story = story.replace(b'<Br/>\n  </CharacterStyleRange>', b'<Note Self="pg-note"><Content>PageStart_12</Content></Note><Note Self="pg-note2"><Content>PageStart_12</Content></Note><HiddenText><CharacterStyleRange AppliedConditions="Condition/PageStart"><Content>PageStart_11</Content></CharacterStyleRange></HiddenText><Br/>\n  </CharacterStyleRange>')
    design = design.replace(b'<p:Story src=', b'<HyperlinkPageDestination Self="HyperlinkPageDestination/twelve" DestinationUniqueKey="44" DestinationPage="pg1"/><Hyperlink Self="page-link" Source="pg-src" DestinationUniqueKey="44"><Properties><Destination type="object">HyperlinkPageDestination/twelve</Destination></Properties></Hyperlink><HyperlinkPageItemSource Self="pg-src" SourcePageItem="frame"/><p:Story src=')
    design = design.replace(b'<p:Spread>', b'<p:Styles><RootCharacterStyleGroup><CharacterStyle Self="CharacterStyle/Both" FontStyle="Bold Italic"/></RootCharacterStyleGroup></p:Styles><p:Spread>')
    story = story.replace(b'Self="placement"', b'Self="placement" PageNumberStyleOverride="CharacterStyle/Both"')
elif case == "reference-split-link":
    story = story.replace(b'<Content>other work</Content>', b'<CharacterStyleRange><Content>other</Content><Br/></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Italic"><Content>work</Content></CharacterStyleRange>')
elif case == "reference-index-groups":
    design = design.replace(b'<Index>', b'<Index><Topic Self="TopicnOther" Name="Other"/><Topic Self="TopicnOtherCopy" Name="Other"/>')
    design = design.replace(b'<CrossReference Self="also"', b'<CrossReference Self="second-see" CrossReferenceType="See" ReferencedTopic="TopicnOther"/><CrossReference Self="also"')
elif case == "reference-index-selection":
    design = design.replace(b'<Topic Self="TopicnArt" Name="Art">', b'<Topic Self="TopicnArtTopicnInk" Name="Unsuitable"/><Topic Self="TopicnArt" Name="Art">')
    design = design.replace(b'CrossReferenceType="See" ReferencedTopic="TopicnArtTopicnInkTopicn"', b'CrossReferenceType="CustomCrossReferenceBefore" ReferencedTopic="TopicnArtTopicnsee InkTopicn"')
elif case == "reference-collision":
    story = story.replace(b'<CrossReferenceSource', b'<ParagraphDestination Self="second" DestinationUniqueKey="7 "/><CrossReferenceSource')
elif case == "reference-deep-index":
    design = design.replace(b'<Index>', b'<Index>'+b''.join(f'<Topic Self="T{i}" Name="T{i}">'.encode() for i in range(11))).replace(b'</Index>',b'</Topic>'*11 + b'</Index>')
elif case == "reference-restart":
    design = design.replace(b'Continuous', b'StoryRestart')
elif case == "reference-amplification":
    design = design.replace(b'C:\\A B\\autre.indd', b' ' * 8000)
    story = story.replace(b'<HyperlinkTextSource Self="external"><Content>other work</Content></HyperlinkTextSource>', b'<HyperlinkTextSource Self="external"/>' * 100)
out = BytesIO()
with ZipFile(out, "w") as archive:
    for name, data in [("designmap.xml", design), ("Stories/Story.xml", story)]:
        archive.writestr(ZipInfo(name), data)
sys.stdout.buffer.write(out.getvalue())
