import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import test from 'node:test'

const expected = {
  "rust/crates/core/data/property-map.json": "b1cce38d840c5a9e94487575ad42cc0f3bafae99625621aad37f0b2eb35002ec",
  "rust/crates/core/data/pantone.json": "53e99e983eab065a24eb5be2ba835291a700d304980254634138a967e2aa63d6",
  "rust/crates/core/data/fontmaps/symbols.json": "28b08370829e881aab2e7baa72498684fe63a2f461847f3443836c4faddc13dc",
  "rust/crates/core/data/fontmaps/w3c-operators.txt": "46280f1aa35866b508318280c343f2e595dbf0822266dbb4191cbb47ee0e4613",
  "rust/crates/core/src/profile-options.json": "b6a249dcb2deb4221c958ae49d84a737f363846f5f1f43075f8da379907697db"
}
function checked(path) {
  const bytes = readFileSync(path)
  assert.equal(createHash('sha256').update(bytes).digest('hex'), expected[path], path)
  return bytes
}

test('ordered property, color, glyph and option tables retain their full values', () => {
  const data = 'rust/crates/core/data/'
  const properties = JSON.parse(checked(data + 'property-map.json')).properties
  assert.equal(properties.length, 461)
  assert.equal(properties.flatMap(p => p.rules).length, 383)
  const colors = JSON.parse(checked(data + 'pantone.json'))
  assert.deepEqual(colors.tables, ['pantone-c-rgb-map', 'pantone-u-rgb-map'])
  assert.deepEqual(['C', 'U'].map(s => colors.entries.filter(([name]) => name.endsWith(' ' + s)).length), [1341,1343])
  assert.equal(colors.entries.length, 2684)
  assert.equal(new Set(colors.entries.map(([name]) => name)).size, 2684)
  const glyphs = JSON.parse(checked(data + 'fontmaps/symbols.json'))
  assert.equal(glyphs.length, 2425)
  assert.deepEqual(Object.fromEntries(Object.entries(Object.groupBy(glyphs, row => row[0]))
    .map(([name, rows]) => [name, rows.length])), {
    'MathType MTCode': 135, 'MT Extra': 32, Symbol: 382, Webdings: 446, Wingdings: 446,
    'Wingdings 2': 434, 'Wingdings 3': 416, 'Euclid Extra': 31, 'Euclid Fraktur': 53,
    'Euclid Math One': 20, 'Euclid Math Two': 30,
  })
  assert.equal(checked(data + 'fontmaps/w3c-operators.txt').toString().trimEnd().split('\n').length, 1027)
  const options = JSON.parse(checked('rust/crates/core/src/profile-options.json'))
  assert.deepEqual(Object.values(options).map(profile => Object.keys(profile).length),
    [19, 16, 8, 3, 7, 5, 8, 3, 4, 10, 4])
  for (const id of ['P004', 'P005', 'P006', 'P007'])
    assert.deepEqual(options[id]['debug-dir-uri'],
      { kind: 'replaced', replacement: 'host.debugArtifacts', sourceDefault: "resolve-uri('debug')" })
})
