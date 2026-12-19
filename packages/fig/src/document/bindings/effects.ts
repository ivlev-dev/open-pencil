import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { isSharedEmpty } from '@open-pencil/scene-graph/node-defaults'
import { resolvedEffectBindings } from '@open-pencil/scene-graph/variables'

/**
 * Resolve bound effect values once hierarchy and modes exist: a file saves the default mode's
 * values even on a layer set to another mode, and Figma resolves them again on open.
 */
export function applyDocumentEffectBindings(
  graph: SceneGraph,
  materialized: readonly SceneNode[]
): void {
  for (const node of materialized) {
    if (isSharedEmpty(node.boundVariables)) continue
    let bound = false
    for (const field in node.boundVariables)
      if (field.startsWith('effects/') && Object.hasOwn(node.boundVariables, field)) {
        bound = true
        break
      }
    if (!bound) continue
    const changes = resolvedEffectBindings(graph, node)
    if (changes.effects) graph.updateNode(node.id, changes)
  }
}
