import { uniq } from 'es-toolkit'

import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'

import type { BoxLayout } from './boxes'

/**
 * How layers are arranged: an ELK layout (see `BoxLayout`), or in a grid, a row, or a column in
 * the order given, starting where the first is.
 */
export type LayerLayout = BoxLayout | 'grid' | 'row' | 'column'

/**
 * A chosen section lays out around its children when all of them were chosen too; a section
 * holding anything else moves as one box, so what was not chosen stays as it was.
 */
function groupsAmong(graph: SceneGraph, chosen: Set<string>): Set<string> {
  const groups = new Set<string>()
  for (const id of chosen) {
    const node = graph.getNode(id)
    if (node?.type !== 'SECTION') continue
    const children = graph.getChildren(id).filter((child) => child.type !== 'CONNECTOR')
    if (children.length > 0 && children.every((child) => chosen.has(child.id))) groups.add(id)
  }
  return groups
}

/**
 * Whether a chosen layer sits inside another chosen layer that moves as one box, rather than one
 * laid out around its children, and so moves with it.
 */
function movesWithAncestor(
  graph: SceneGraph,
  node: SceneNode,
  given: SceneNode[],
  groups: Set<string>
): boolean {
  const ids = new Set(given.map((candidate) => candidate.id))
  for (
    let ancestor = node.parentId ? graph.getNode(node.parentId) : undefined;
    ancestor;
    ancestor = ancestor.parentId ? graph.getNode(ancestor.parentId) : undefined
  ) {
    if (ids.has(ancestor.id) && !groups.has(ancestor.id)) return true
  }
  return false
}

/**
 * The layers an arrangement takes: the chosen ones, each section among them laid out around the
 * chosen layers it holds, and those that move with a chosen ancestor kept inside it.
 */
export function chosenLayers(graph: SceneGraph, ids: string[]) {
  const given = uniq(ids)
    .map((id) => graph.getNode(id))
    .filter(
      (node): node is SceneNode =>
        node !== undefined && node.type !== 'CONNECTOR' && node.type !== 'CANVAS'
    )
  const groups = groupsAmong(graph, new Set(given.map((node) => node.id)))
  // A layer inside another chosen layer that is not laid out around it moves with that layer.
  const nodes = given.filter((node) => !movesWithAncestor(graph, node, given, groups))
  const inGroup = (node: SceneNode) => node.parentId !== null && groups.has(node.parentId)
  return { nodes, groups, inGroup, top: nodes.filter((node) => !inGroup(node)) }
}

export function isLine(layout: LayerLayout) {
  return layout === 'grid' || layout === 'row' || layout === 'column'
}

/** Why `arrangeLayers` would refuse these layers with `layout`, or null when it takes them. */
export function arrangeProblem(
  graph: SceneGraph,
  ids: string[],
  layout: LayerLayout
): string | null {
  const { nodes, top } = chosenLayers(graph, ids)
  // Grid, row, and column place layers in their parents' axes, so the layers must share one.
  if (isLine(layout)) {
    return new Set(nodes.map((node) => node.parentId)).size > 1
      ? 'Layers to place in a grid, row, or column must share a parent'
      : null
  }
  return new Set(top.map((node) => node.parentId)).size > 1
    ? 'Layers to arrange must share a parent, apart from those in chosen sections'
    : null
}
