import type { Handle, StageRef } from '../generated/contracts.js'

// A chain of Worker-applied patches publishes only its last stage. Releasing
// that handle must collect the private parent and every intermediate patch.
export class StageOwnership {
  private documents = new Map<number, Map<number, { parent: number, root: StageRef }>>()
  record(publicId: Handle, parent: Handle, root: StageRef) {
    let stages = this.documents.get(parent.session)
    if (!stages) this.documents.set(parent.session, stages = new Map())
    stages.set(publicId.slot, { parent: parent.slot, root })
  }
  observeEditorial(id: Handle, compound: Handle) {
    // buildEditorial creates a private native compound. Its identity becomes available
    // when Rust returns an editorial view, and the host can then release it directly.
    const stages = this.documents.get(id.session)
    let entry = stages?.get(id.slot)
    while (entry?.root.kind === 'editorial') {
      const parent = stages!.get(entry.parent)
      if (parent?.root.kind !== 'editorial') {
        entry.parent = compound.slot
        return
      }
      entry = parent
    }
  }
  releaseRoot(stage: StageRef) {
    const root = this.documents.get(stage.id.session)?.get(stage.id.slot)?.root
    return root?.kind === stage.kind ? root : stage
  }
  forget(stage: StageRef) {
    const stages = this.documents.get(stage.id.session)
    if (!stages) return
    const removed = new Set([stage.id.slot, this.releaseRoot(stage).id.slot])
    // Stage slots increase in creation order, so each parent precedes its children.
    for (const [slot, entry] of stages) {
      if (removed.has(slot) || removed.has(entry.root.id.slot) || removed.has(entry.parent)) {
        stages.delete(slot)
        removed.add(slot)
      }
    }
    if (!stages.size) this.documents.delete(stage.id.session)
  }
  close(session: number) { this.documents.delete(session) }
}
