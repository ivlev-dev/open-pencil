import type { SceneNode } from './types'

export function markSourceFieldsEdited(node: SceneNode, changeKeys: string[]): void {
  if (changeKeys.length === 0) return
  const current = node.source.editedFields
  if (current.length === 0) {
    // Most marks are the first edit of an imported layer; avoid building a Set for it.
    node.source.editedFields = [...new Set(changeKeys)]
    return
  }
  let changed = false
  for (const key of changeKeys) {
    if (!current.includes(key)) {
      changed = true
      break
    }
  }
  if (!changed) return
  const editedFields = new Set(current)
  for (const key of changeKeys) editedFields.add(key)
  node.source.editedFields = [...editedFields]
}
