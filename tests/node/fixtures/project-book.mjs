import { createHash } from 'node:crypto'
import { collectAssembly, createIdmlClient, projectDocument } from '@spectral_labs/idmlflow'
import { createNodeIdmlWorkerFactory, createNodePandocAstPort } from '@spectral_labs/idmlflow/node'

export async function projectBook({ inputs, limits, budget, mapping, references, imageConversion }, pandocWasmPath, keys, consume) {
  const source = await collectAssembly(inputs.map(f => ({ relativePath: f.name, file: new Blob([Uint8Array.from(f.bytes)]) })), { limits })
  const client = createIdmlClient({ limits, workerFactory: createNodeIdmlWorkerFactory() })
  const port = createNodePandocAstPort({ budget, pandocWasmPath, timeoutMs: 30000 })
  try {
    const book = source.documents.find(f => f.relativePath === 'Book.idml')
    const id = (await client.open(await book.openInput())).value
    const editorial = (await client.buildEditorial(id, {})).value
    const mapped = (await client.applyMapping(editorial, mapping)).value
    for (const key of keys) {
      const [format, ...variants] = key.split('-')
      const reference = variants.includes('reference')
      const referenceDoc = reference ? { filename: 'References/Édition.' + format, bytes: Uint8Array.from(references[format]) } : undefined
      const metadata = format === 'markdown' ? {} : { title: { kind: 'MetaString', value: 'Meridian atlas qualification' }, lang: { kind: 'MetaString', value: 'en' } }
      const hash = data => createHash('sha256').update(data).digest('hex')
      let input
      const observed = { ...port, exportAst(ast, format, options) {
        input = { ast: hash(JSON.stringify(ast)), files: Object.fromEntries(Object.entries(options.files ?? {}).map(([name, bytes]) => [name, hash(bytes)])) }
        if (options.referenceDoc) input.reference = [options.referenceDoc.filename, hash(options.referenceDoc.bytes)]
        return port.exportAst(ast, format, options)
      } }
      const options = { budget, referenceDoc, imageConversion, ...(variants.includes('media') && { markdownMediaDirectory: 'media' }) }
      const result = await projectDocument(client, mapped, { format, metadata }, observed, book.resourceHost, options)
      await consume(result, key, input)
    }
    if (source.ownedBytes !== 0) throw new Error('Assembly still owns resource leases')
  } finally { await port.dispose(); await client.dispose(); source.dispose() }
}
