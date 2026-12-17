import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'

function inAutoLayout(graph: SceneGraph, node: SceneNode): boolean {
  const parent = node.parentId ? graph.getNode(node.parentId) : undefined
  return parent !== undefined && parent.layoutMode !== 'NONE'
}

/**
 * Adds the outermost auto-layout frame holding `id`, the frame itself or one around it. A restore
 * requires the frame to be an auto-layout one; an atomic edit lays out its scope either way.
 */
export function addLayoutScope(
  graph: SceneGraph,
  scopes: Set<string>,
  id: string,
  requireAutoLayout: boolean
): void {
  const scope = graph.closest(id, (node) => !inAutoLayout(graph, node))
  if (!scope || scope.id === graph.rootId) return
  if (requireAutoLayout && scope.layoutMode === 'NONE') return
  scopes.add(scope.id)
}

/** The scopes with no other scope above them, so each changed layer is laid out once. */
export function outermostLayoutScopes(graph: SceneGraph, scopes: ReadonlySet<string>): string[] {
  return [...scopes].filter((id) => {
    const parentId = graph.getNode(id)?.parentId
    return !parentId || !graph.closest(parentId, (node) => scopes.has(node.id))
  })
}
