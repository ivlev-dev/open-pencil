import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import {
  createStyleBindingLookup,
  resolvedEffectBindings,
  resolvedNumericBindings,
  resolvedRunBindings,
  resolvedValueBindings,
  type TextStyleLookup
} from '@open-pencil/scene-graph/variables'

/**
 * Figma draws the value a bound field stores until something makes it resolve the binding
 * again, so each node is written with its bindings resolved for its mode, as a graph bound
 * without the editor keeps stale numbers. A bound paint is written as it stores its color and
 * opacity, which are Figma's cache of its variable, edits included.
 */
function hasBoundVariables(node: SceneNode): boolean {
  for (const _ in node.boundVariables) if (Object.hasOwn(node.boundVariables, _)) return true
  return false
}

export function nodeWithResolvedBindings(
  graph: SceneGraph,
  node: SceneNode,
  styles: TextStyleLookup
): SceneNode {
  // Only text styles can bind fields a layer does not list itself; most layers bind nothing.
  if (node.type !== 'TEXT' && !hasBoundVariables(node)) return node
  const numeric = resolvedNumericBindings(graph, node, styles)
  const value = resolvedValueBindings(graph, node)
  const runs = node.styleRuns.length > 0 ? resolvedRunBindings(graph, node, styles) : {}
  const effects = resolvedEffectBindings(graph, node)
  const changes = { ...numeric, ...value, ...runs, ...effects }
  return Object.keys(changes).length > 0 ? { ...node, ...changes } : node
}

interface ExportedNodes {
  graph: SceneGraph
  resolvedNodes?: WeakMap<SceneNode, SceneNode>
  textStyles?: TextStyleLookup
}

/**
 * `nodeWithResolvedBindings` once per node for one export. Bindings do not change while a document
 * is written, and an instance's overrides claim the same layers once per overridden field.
 */
export function exportedNode(context: ExportedNodes, node: SceneNode): SceneNode {
  context.resolvedNodes ??= new WeakMap()
  let resolved = context.resolvedNodes.get(node)
  if (!resolved) {
    context.textStyles ??= createStyleBindingLookup(context.graph)
    resolved = nodeWithResolvedBindings(context.graph, node, context.textStyles)
    context.resolvedNodes.set(node, resolved)
  }
  return resolved
}

export function asResolved(context: ExportedNodes, copy: SceneNode): SceneNode {
  context.resolvedNodes ??= new WeakMap()
  context.resolvedNodes.set(copy, copy)
  return copy
}
