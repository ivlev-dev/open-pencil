import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { readSpecBlock, type SpecBlock, type SpecBlockKind } from '@open-pencil/scene-graph/specs'

import type { SpecTextLayer } from './text'
import { specTokenRef } from './tokens/inline'

/** The bold weight Markdown marks use. */
const BOLD = 700

/** A weight heavier than a block's own `weight`, which its bold words take. */
export function heavierWeight(weight: number): number {
  return weight < BOLD ? BOLD : 900
}

/** Blocks whose words are a text typed into in place. */
export const SPEC_PROSE_KINDS: ReadonlySet<SpecBlockKind> = new Set([
  'heading',
  'paragraph',
  'list',
  'quote'
])

/** A prose block of a spec, with the text typed into it and the tree it was recorded as. */
export interface ProseBlock {
  layer: SceneNode
  block: SpecBlock
  text: SpecTextLayer
  index: number
}

/** The prose block a layer of a spec draws, and the text typed into it; null for any other. */
export function proseBlock(graph: SceneGraph, layer: SceneNode): ProseBlock | null {
  const block = readSpecBlock(layer)
  if (!block || !SPEC_PROSE_KINDS.has(block.kind) || layer.type !== 'TEXT') return null
  const spec = layer.parentId ? graph.getNode(layer.parentId) : undefined
  if (spec?.type !== 'SPEC') return null
  const text = { ...layer, tokenRef: specTokenRef(graph, spec.id) }
  return { layer, block, text, index: spec.childIds.indexOf(layer.id) }
}

/** The nearest spec layer a layer belongs to, and the block it is or sits in; null outside a spec. */
export function specBlockOf(
  graph: SceneGraph,
  node: SceneNode
): { spec: SceneNode; layer: SceneNode } | null {
  const spec = graph.closest(node.id, (candidate) => candidate.type === 'SPEC')
  const layer = spec && graph.closest(node.id, (candidate) => candidate.parentId === spec.id)
  return spec && layer ? { spec, layer } : null
}

/** Whether a line of a list or quote holds no words; a checklist item's box is drawn, not typed. */
export function isEmptyLine(line: string): boolean {
  return line.trim() === ''
}

/** The last line of a text, from the character after its last line break. */
export function lastLineStart(text: string): number {
  return text.lastIndexOf('\n') + 1
}
