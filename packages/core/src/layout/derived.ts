import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { LAYOUT_AFFECTING_KEYS } from '@open-pencil/scene-graph/fields'

import { invalidateLayoutCache } from './cache'
import { keepsOwnAxes } from './turn/kind'

/** Edits that make saved geometry stale: layout fields, visibility, and text laid out again. */
const LAYOUT_EDIT_FIELDS: ReadonlySet<string> = new Set([
  ...LAYOUT_AFFECTING_KEYS,
  'visible',
  'derivedLayout'
])

function hasEditedLayout(node: SceneNode): boolean {
  return node.source.editedFields.some((field) => LAYOUT_EDIT_FIELDS.has(field))
}

/** The layers in each .fig frame's flow when layout first saw them, as its page opened. */
const savedFlows = new WeakMap<SceneGraph, Map<string, string>>()
/** Frames whose flow, or a flow inside it, lost or gained a layer since; kept until reload. */
const restructured = new WeakMap<SceneGraph, Set<string>>()
/** Frames that last laid out without their saved geometry, for the frames around them. */
const reflowed = new WeakMap<SceneGraph, Set<string>>()

function graphState<T>(states: WeakMap<SceneGraph, T>, graph: SceneGraph, create: () => T): T {
  let state = states.get(graph)
  if (!state) {
    state = create()
    states.set(graph, state)
  }
  return state
}

function flowOf(graph: SceneGraph, node: SceneNode): SceneNode[] {
  const flow: SceneNode[] = []
  for (const childId of node.childIds) {
    const child = graph.getNode(childId)
    if (child && child.layoutPositioning !== 'ABSOLUTE') flow.push(child)
  }
  return flow
}

/** Whether any child in the flow saved a derived size, which makes saved layout worth checking. */
function flowHasDerivedLayout(graph: SceneGraph, node: SceneNode): boolean {
  for (const childId of node.childIds) {
    const child = graph.getNode(childId)
    if (child && child.layoutPositioning !== 'ABSOLUTE' && child.derivedLayout) return true
  }
  return false
}

/**
 * Loading a file adds, moves, and removes layers too, so structure edits are told from it by
 * comparing the layers in a frame's flow, in order, with those layout first saw. A layer that
 * ignores auto layout, or stops ignoring it, leaves or joins the flow.
 */
function flowChanged(graph: SceneGraph, node: SceneNode, flow = flowOf(graph, node)): boolean {
  const seen = graphState(savedFlows, graph, () => new Map<string, string>())
  const ids = flow.map((child) => child.id).join(',')
  const saved = seen.get(node.id)
  if (saved === undefined) seen.set(node.id, ids)
  return saved !== undefined && saved !== ids
}

/**
 * Records that a layer joined, left, or moved in `parentId`'s children, as an editor sees an edit
 * happen, so the frame stops keeping saved geometry even if layout never ran on it before.
 */
export function markFlowChanged(graph: SceneGraph, parentId: string): void {
  invalidateLayoutCache(graph)
  graphState(restructured, graph, () => new Set<string>()).add(parentId)
}

/**
 * Whether layout still keeps the geometry saved for `frame` and its flow. A frame stops once a
 * layer joins, leaves, or moves in its flow or a flow inside it, or once it or a layer in its flow
 * has its layout edited, such as by adding auto layout or a gap or restyling text. That holds for
 * layers read without a source format too, as a .fig file's components and instances are.
 */
export function keepsSavedLayout(graph: SceneGraph, frame: SceneNode): boolean {
  const fromFig = frame.source.format === 'fig'
  // Nothing saved to keep: the usual case outside documents read from files.
  if (
    !fromFig &&
    !frame.derivedLayout &&
    (frame.childIds.length === 0 || !flowHasDerivedLayout(graph, frame))
  ) {
    return true
  }
  const flow = flowOf(graph, frame)
  const stale = graphState(restructured, graph, () => new Set<string>())
  if (stale.has(frame.id)) return false
  // Layout runs inner frames first, so a changed flow deep inside is already marked.
  if (
    flowChanged(graph, frame, flow) ||
    flow.some((child) => stale.has(child.id) || flowChanged(graph, child))
  ) {
    stale.add(frame.id)
    return false
  }
  // A flow inside edited by now resizes this one, but a cancelled preview gives it back.
  const last = graphState(reflowed, graph, () => new Set<string>())
  const keeps =
    !hasEditedLayout(frame) && !flow.some((child) => hasEditedLayout(child) || last.has(child.id))
  if (keeps) last.delete(frame.id)
  else last.add(frame.id)
  return keeps
}

/** An instance read from a .fig file keeps the layout the file saved for it. */
export function preservesImportedInstanceLayout(node: SceneNode): boolean {
  return node.type === 'INSTANCE' && node.source.format === 'fig'
}

/**
 * Whether an auto layout frame's parent lays its whole subtree out in the parent's own pass, so
 * computing it on its own first would repeat that work. Turned frames, grids, detached derived
 * layouts, shapes with text, and anything the parent does not place in its flow lay out alone.
 */
export function laidOutInlineWithParent(graph: SceneGraph, node: SceneNode): boolean {
  const parent = node.parentId ? graph.getNode(node.parentId) : undefined
  if (
    !parent ||
    (parent.layoutMode !== 'HORIZONTAL' && parent.layoutMode !== 'VERTICAL') ||
    preservesImportedInstanceLayout(parent)
  ) {
    return false
  }
  return (
    node.visible &&
    node.layoutPositioning !== 'ABSOLUTE' &&
    (node.layoutMode === 'HORIZONTAL' || node.layoutMode === 'VERTICAL') &&
    keepsOwnAxes(node) &&
    node.type !== 'SHAPE_WITH_TEXT' &&
    !preservesImportedInstanceLayout(node) &&
    !usesDetachedDerivedLayout(graph, node)
  )
}

export function usesDetachedDerivedLayout(graph: SceneGraph, child: SceneNode): boolean {
  const derived = child.derivedLayout
  if (!derived || child.layoutMode === 'NONE' || child.layoutGrow > 0) return false
  const isRow = child.layoutMode === 'HORIZONTAL'
  const widthSizing = isRow ? child.primaryAxisSizing : child.counterAxisSizing
  const heightSizing = isRow ? child.counterAxisSizing : child.primaryAxisSizing
  return (
    ((widthSizing === 'HUG' && derived.width !== undefined) ||
      (heightSizing === 'HUG' && derived.height !== undefined)) &&
    keepsSavedLayout(graph, child)
  )
}
