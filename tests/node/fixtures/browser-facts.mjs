import historical from './browser-facts.json' with { type: 'json' }

// Saved Chromium output for the DOCX 0.2.0 writer policy. The historical
// transport inputs, reference, and non-DOCX readbacks remain the oracle.
export const browserFacts = {
  ...historical,
  docx: {
    ...historical.docx,
    sha256: 'a0c97986473553c333f6ba3ae2875db848228cda7b17d5e5d0263f576a846bf9',
    inspectionSha256: '6c3a91917ad02f68110a0f05541c05965866de82a7a80c1e1e04eb6c47350331',
  },
  'docx-reference': {
    ...historical['docx-reference'],
    sha256: '34782264dd5bce5a73d75f4a2b67ed1bd663521042207059477d947edf8e8e2d',
    inspectionSha256: '649e4f1c9a40c257349a9d01f6b5e8fa657cbe04d2b045235153adbc117bd020',
  },
}
