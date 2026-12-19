import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { SPEC_WIDTH, specFrameFields } from '@open-pencil/scene-graph/generated'

import { appendSpecBlock } from './layers'
import type { ParsedSpecBlock } from './parse'

/** A new, empty spec; draw its Markdown with `renderSpecMarkdown` and lay it out. */
export function createSpecNode(
  graph: SceneGraph,
  parentId: string,
  props: Partial<SceneNode> = {}
): SceneNode {
  return graph.createNode('SPEC', parentId, {
    name: 'Spec',
    width: SPEC_WIDTH,
    height: 1,
    ...specFrameFields(),
    ...props
  })
}

/**
 * Draws `layer`'s static block again as a new layer in its place, as a token table does once the
 * collection it names appears or goes; null for an instance block, which loads what it draws.
 */
export function replaceBlockLayer(
  graph: SceneGraph,
  spec: SceneNode,
  layer: SceneNode,
  block: ParsedSpecBlock
): SceneNode | null {
  const index = spec.childIds.indexOf(layer.id)
  const fresh = appendSpecBlock(graph, spec, block)
  if (!fresh) return null
  graph.insertChildAt(fresh.id, spec.id, index)
  graph.deleteNode(layer.id)
  return fresh
}
