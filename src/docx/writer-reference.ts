import type { PandocAstBudget } from '../pandoc/types.js'
import type { RuntimeAccounting, RuntimeLease } from '../runtime-accounting.js'
import { effectsPath, stylesPath } from './opc.js'
import { editDocxPackage } from './package.js'
import type { DocxReference, WordStylePlan } from './styles.js'
import { applyXmlEdits, isElement, word, type XmlEdit } from './xml.js'

// Pandoc 3.9 ignores an omitted type when looking up a custom paragraph by
// primary. Give it an explicit type only for the selected reference IDs.
export async function prepareWordReference(bytes: Uint8Array<ArrayBuffer>, refs: DocxReference, plan: WordStylePlan,
  nativeParagraph: string | undefined, budget: PandocAstBudget, signal: AbortSignal, accounting?: RuntimeAccounting, owner?: RuntimeLease) {
  const active = (id: string) => plan.byId.has(id) || id === nativeParagraph
  function needsType(index: DocxReference['styles']) {
    if (index) for (const [id, definition] of index.ids) if (definition.defaultedFamily && active(id)) return true
    return false
  }
  const primary = needsType(refs.styles), effects = needsType(refs.effects)
  if (!primary && !effects) return bytes
  return editDocxPackage(bytes, { ...budget, maxOutputBytes: budget.maxInputBytes }, signal, accounting, owner, async parts => {
    for (const path of [stylesPath, effectsPath]) {
      if (!(path === stylesPath ? primary : effects)) continue
      await parts.xml(path, (part, scratch) => {
        const edits: XmlEdit[] = []
        for (const style of part.root.children) {
          if (!isElement(style, 'style')) continue
          const definition = Object.values(style.tag.attributes)
          const id = definition.find(a => a.uri === word && a.local === 'styleId')
          if (!id || !active(id.value) || definition.some(a => a.uri === word && a.local === 'type')) continue
          scratch?.grow('Word reference family edit', 192 + 4 * id.prefix.length)
          const offset = style.start + 1 + style.tag.name.length
          edits.push({ start: offset, end: offset, value: ' ' + id.prefix + ':type="paragraph"' })
        }
        return applyXmlEdits(part, edits, scratch)
      })
    }
  })
}
