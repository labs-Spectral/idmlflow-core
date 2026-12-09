// Word implementation limits and reserved families, MS-OI29500 §§2.1.237 and 2.1.242.
// JavaScript string length counts UTF-16 code units, including both halves of a surrogate pair.
export const wordStyleLimit = 253
export const nameLengthMessage = 'Word primary name and aliases, including comma separators, must fit 253 UTF-16 code units'
export const idLengthMessage = 'Word style ID must fit 253 UTF-16 code units'

// Only the documented numbered variants belong to these families.
const paragraphNames = new Set((
  'annotation subject|annotation text|Balloon Text|Bibliography|Block Text|Body Text|Body Text 2|Body Text 3|' +
  'Body Text First Indent|Body Text First Indent 2|Body Text Indent|Body Text Indent 2|Body Text Indent 3|' +
  'caption|Closing|Date|Document Map|E-mail Signature|endnote text|envelope address|envelope return|' +
  'footer|footnote text|header|HTML Address|HTML Bottom of Form|HTML Preformatted|HTML Top of Form|' +
  'index heading|Intense Quote|List Paragraph|macro|Message Header|No Spacing|Normal|Normal (Web)|' +
  'Normal Indent|Note Heading|Plain Text|Quote|Revision|Salutation|Signature|Subtitle|table of authorities|' +
  'table of figures|Title|toa heading|TOC Heading'
).toUpperCase().split('|'))
const characterNames = new Set((
  'annotation reference|Book Title|Default Paragraph Font|Emphasis|endnote reference|FollowedHyperlink|' +
  'footnote reference|HTML Acronym|HTML Cite|HTML Code|HTML Definition|HTML Keyboard|HTML Sample|HTML Typewriter|' +
  'HTML Variable|Hyperlink|Intense Emphasis|Intense Reference|line number|page number|Placeholder Text|Strong|' +
  'Subtle Emphasis|Subtle Reference'
).toUpperCase().split('|'))
const tablePattern = /^(?:(?:COLORFUL (?:GRID|LIST|SHADING)|DARK LIST|LIGHT (?:GRID|LIST|SHADING)|MEDIUM (?:GRID [1-3]|(?:LIST|SHADING) [12]))(?: ACCENT [1-6])?|NORMAL TABLE|TABLE (?:3D EFFECTS [1-3]|CLASSIC [1-4]|COLORFUL [1-3]|COLUMNS [1-5]|CONTEMPORARY|ELEGANT|GRID(?: [1-8])?|LIST [1-8]|PROFESSIONAL|SIMPLE [1-3]|SUBTLE [12]|THEME|WEB [1-3]))$/

export function reservedWordFamily(displayKey: string) {
  if (characterNames.has(displayKey)) return 'character'
  if (paragraphNames.has(displayKey) || /^(?:(?:HEADING|INDEX|TOC) [1-9]|LIST(?: (?:BULLET|CONTINUE|NUMBER))?(?: [2-5])?)$/.test(displayKey)) return 'paragraph'
  if (tablePattern.test(displayKey)) return 'table'
  if (/^(?:NO LIST|OUTLINE LIST [1-3])$/.test(displayKey)) return 'numbering'
}
