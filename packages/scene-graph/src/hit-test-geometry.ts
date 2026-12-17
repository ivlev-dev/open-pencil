import { getWorldMatrix, isTransformed } from './coordinate'
import type { SceneGraph } from './graph'
import Matrix from './matrix'
import type { SceneNode } from './types'

export function hasTransformedAncestor(
  node: SceneNode,
  graph: SceneGraph,
  cache: Map<string, boolean>
): boolean {
  const cached = cache.get(node.id)
  if (cached !== undefined) return cached
  const parent = node.parentId ? graph.getNode(node.parentId) : undefined
  const transformed =
    isTransformed(node) || (parent ? hasTransformedAncestor(parent, graph, cache) : false)
  cache.set(node.id, transformed)
  return transformed
}

/** Whether the point lies in the node's box, grown by `pad` canvas units on every side. */
export function containsPoint(
  px: number,
  py: number,
  node: SceneNode,
  graph: SceneGraph,
  transformCache: Map<string, boolean>,
  pad = 0
): boolean {
  if (!hasTransformedAncestor(node, graph, transformCache)) {
    const absolute = graph.getAbsolutePosition(node.id)
    return (
      px >= absolute.x - pad &&
      px <= absolute.x + node.width + pad &&
      py >= absolute.y - pad &&
      py <= absolute.y + node.height + pad
    )
  }

  const m = getWorldMatrix(node, graph)

  const inv = Matrix.invert(m)
  if (!inv) return false

  const [localX, localY] = Matrix.mapPoints(inv, [px, py])
  return (
    localX >= -pad && localX <= node.width + pad && localY >= -pad && localY <= node.height + pad
  )
}

/** Whether a point at canvas coordinates lies in an untransformed box at `absoluteX`/`absoluteY`. */
export function containsInBox(
  px: number,
  py: number,
  node: SceneNode,
  absoluteX: number,
  absoluteY: number,
  pad: number
): boolean {
  return (
    px >= absoluteX - pad &&
    px <= absoluteX + node.width + pad &&
    py >= absoluteY - pad &&
    py <= absoluteY + node.height + pad
  )
}
