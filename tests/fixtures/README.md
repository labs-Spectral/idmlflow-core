# Conversion fixtures

The fixture index records the generator, SHA-256 digest and resource manifest for each synthetic IDML input. From the repository root, run a generator with its case name and redirect its standard output to an IDML file. For example:

```sh
python3 tests/fixtures/synthetic/package/generate.py basic > basic.idml
```

The native tests regenerate the inputs they use and check their digests before conversion. The compatibility fixtures cover complete operation responses, including refusals, diagnostics, settings, artifact order and content. The raw Hub cases also check XML node boundaries directly.

The writer fixtures exercise embedded and linked resources, reference documents, metadata and document structure. The native thin-space fixture is an authored InDesign export. Its expected recomposition hashes cover both the identity operation and a changed story.
