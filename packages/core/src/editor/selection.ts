import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { getWorldMatrix } from '@open-pencil/scene-graph/coordinate'
import { generatedFrameOwner, isGeneratedFrame } from '@open-pencil/scene-graph/generated'
import type { DrawnPoint } from '@open-pencil/scene-graph/hit-test'
import Matrix from '@open-pencil/scene-graph/matrix'
import type { Vector } from '@open-pencil/scene-graph/primitives'

import type { SkiaRenderer } from '#core/canvas/renderer/skia'
import { LAYER_HIT_PAD } from '#core/constants'
import { resolveEditorProfile } from '#core/editor/views/profile'
import { canvasRootId, stagedSlide } from '#core/editor/views/stage'
import { motionAtPlayhead, type MotionView } from '#core/geometry/motion'
import { createSceneGeometry } from '#core/geometry/scene'

import { createSelectionOverlayActions } from './selection/overlays'
import type { EditorContext } from './types'

export function createSelectionActions(ctx: EditorContext) {
  function nested(a: string, b: string) {
    return ctx.graph.isDescendant(a, b) || ctx.graph.isDescendant(b, a)
  }

  /** The outermost of the layers: one inside another listed layer is dropped. */
  function outermost(ids: string[]): Set<string> {
    const listed = new Set(ids)
    return new Set(
      ids.filter((id) => {
        const parentId = ctx.graph.getNode(id)?.parentId
        return !parentId || !ctx.graph.closest(parentId, (node) => listed.has(node.id))
      })
    )
  }

  /** A generated frame's sublayer is selected as the frame, such as a sticky note's body. */
  function selectable(id: string): string {
    const node = ctx.graph.getNode(id)
    return (node && generatedFrameOwner(ctx.graph, node)?.id) ?? id
  }

  /**
   * Figma never selects a layer together with one of its ancestors. A plain selection keeps the
   * outermost layers; adding a layer replaces its selected ancestors and descendants.
   */
  function select(requested: string[], additive = false) {
    const ids = requested.map(selectable)
    if (!additive) {
      ctx.setSelectedIds(outermost(ids))
      return
    }
    let next = new Set(ctx.state.selectedIds)
    for (const id of ids) {
      if (next.has(id)) {
        next.delete(id)
        continue
      }
      next = new Set([...next].filter((other) => !nested(other, id)))
      next.add(id)
    }
    ctx.setSelectedIds(next)
  }

  function clearSelection() {
    ctx.setSelectedIds(new Set())
  }

  function selectAll() {
    const children = ctx.graph.getChildren(ctx.state.currentPageId)
    ctx.setSelectedIds(new Set(children.map((n) => n.id)))
  }

  function selectInverse() {
    const children = ctx.graph.getChildren(ctx.state.currentPageId)
    ctx.setSelectedIds(
      new Set(children.filter((node) => !ctx.state.selectedIds.has(node.id)).map((node) => node.id))
    )
  }

  function validateEnteredContainer() {
    if (ctx.state.enteredContainerId && !ctx.graph.getNode(ctx.state.enteredContainerId)) {
      ctx.state.enteredContainerId = null
    }
  }

  function enterContainer(id: string) {
    ctx.state.enteredContainerId = id
  }

  /**
   * Enters the container a click reached the layer through, as a double-click would have: its
   * parent, unless that is the page or a container a click looks into by itself (a top-level
   * frame in a design, a section, a component set), which is never entered.
   */
  function enterContainerOf(nodeId: string) {
    const parentId = ctx.graph.getNode(nodeId)?.parentId ?? null
    const { framesOpen } = resolveEditorProfile(ctx.state)
    const entered =
      parentId &&
      parentId !== ctx.state.currentPageId &&
      !ctx.graph.isOpenContainer(parentId, framesOpen)
    ctx.state.enteredContainerId = entered ? parentId : null
  }

  /** Leaves every entered container; a press on nothing lands on the page, as in Figma. */
  function exitContainers() {
    ctx.state.enteredContainerId = null
  }

  /** The selected layers as nodes, in selection order. */
  function selectedNodes() {
    return [...ctx.state.selectedIds].flatMap((id) => {
      const node = ctx.graph.getNode(id)
      return node ? [node] : []
    })
  }

  /**
   * Replaces each selected layer that has children with its children, as Figma's Enter does, and
   * keeps the others selected; a selection where none has children stays. A generated frame, such
   * as a sticky note, has none to offer: its template owns its layers.
   */
  function selectChildren() {
    const nodes = selectedNodes()
    const opens = (node: (typeof nodes)[number]) =>
      !isGeneratedFrame(node) && node.childIds.length > 0
    if (!nodes.some(opens)) return
    select(nodes.flatMap((node) => (opens(node) ? node.childIds : [node.id])))
  }

  /** Selects the parents of the selected layers; layers directly on the page stay selected. */
  function selectParent() {
    const nodes = selectedNodes()
    const parents = nodes.map((node) => {
      const parent = node.parentId ? ctx.graph.getNode(node.parentId) : undefined
      return parent && parent.type !== 'CANVAS' ? parent.id : node.id
    })
    if (parents.some((id, index) => id !== nodes[index].id)) select(parents)
  }

  /**
   * Moves each selected layer to its sibling, wrapping at the ends. Next goes down the layers
   * panel, which lists the topmost layer first, so it steps back through the children.
   */
  function selectSibling(step: 1 | -1) {
    const nodes = selectedNodes()
    if (nodes.length === 0) return
    select(
      nodes.map((node) => {
        if (generatedFrameOwner(ctx.graph, node)) return node.id
        const siblings = node.parentId ? (ctx.graph.getNode(node.parentId)?.childIds ?? []) : []
        const index = siblings.indexOf(node.id)
        if (index === -1) return node.id
        return siblings[(index - step + siblings.length) % siblings.length]
      })
    )
  }

  /**
   * The layer a click selects, found from the page: the selection and the entered container open
   * their ancestors, so an entered container never limits where a click lands, as in Figma.
   */
  function hitTestAtPoint(cx: number, cy: number, deep = false): SceneNode | null {
    return hitAt(cx, cy, deep, false)
  }

  /**
   * As `hitTestAtPoint`, with locked layers hit (`locked`), as a right-click hits them. While a
   * Motion timeline is open, layers are hit where it draws them.
   */
  function hitAt(cx: number, cy: number, deep: boolean, locked: boolean): SceneNode | null {
    const renderer = ctx.getRenderer()
    if (!renderer) return null
    const pad = LAYER_HIT_PAD / ctx.state.zoom
    const scope = canvasRootId(ctx.graph, ctx.state)
    if (ctx.state.enteredContainerId && !ctx.graph.getNode(ctx.state.enteredContainerId)) {
      ctx.state.enteredContainerId = null
    }
    const playhead = ctx.state.motionPlayhead
    const drawn = playhead
      ? drawnPoints(
          ctx.graph,
          motionAtPlayhead(ctx.graph, { ...playhead, sceneVersion: ctx.state.sceneVersion })
        )
      : undefined
    return deep
      ? ctx.graph.hitTestDeep(cx, cy, scope, pad, drawn)
      : ctx.graph.hitTestSelectable(cx, cy, scope, ctx.state.selectedIds, {
          pad,
          framesOpen: resolveEditorProfile(ctx.state).framesOpen,
          enteredId: ctx.state.enteredContainerId,
          locked,
          drawn
        })
  }

  /**
   * A name drawn on a pane's overlay canvas, in draw order: a component's label, then a section
   * title, then a frame title. A right-click hits a locked layer's name as it hits its body.
   */
  function labelAt(renderer: SkiaRenderer, cx: number, cy: number): SceneNode | null {
    // A slide on the stage hides every name around it, as the canvas draws none there.
    if (stagedSlide(ctx.graph, ctx.state)) return null
    const preview = ctx.state.rotationPreview
    const graph = ctx.graph
    const filter = { locked: true }
    if (typeof renderer.hitTestComponentLabel === 'function') {
      const component = renderer.hitTestComponentLabel(graph, cx, cy, preview, filter)
      if (component) return component
    }
    if (typeof renderer.hitTestSectionTitle === 'function') {
      const section = renderer.hitTestSectionTitle(graph, cx, cy, preview, filter)
      if (section) return section
    }
    return typeof renderer.hitTestFrameTitle === 'function'
      ? renderer.hitTestFrameTitle(graph, cx, cy, preview, filter)
      : null
  }

  /**
   * Selects what a right-click is over, as Figma does: the layer a click would select, a locked
   * one included, or else the frame or section whose empty area is under the point, which a click
   * leaves for a marquee. A name above a frame, section, or component is part of that layer, read
   * from `renderer` (the pane's overlay canvas; the editor's current canvas when omitted). The
   * entered container follows the selection, as it does after a press. Returns the layer it hit.
   * `keepSelectionOnMiss` leaves the selection alone when nothing is hit, as the Comment tool's
   * right-click does in Figma.
   */
  function selectAtPoint(
    cx: number,
    cy: number,
    renderer?: SkiaRenderer | null,
    { keepSelectionOnMiss = false }: { keepSelectionOnMiss?: boolean } = {}
  ): SceneNode | null {
    // Each pane hit-tests names with its own page, zoom, viewport, and label cache.
    const labels = renderer === undefined ? ctx.getRenderer() : renderer
    const hit =
      (labels ? labelAt(labels, cx, cy) : null) ??
      hitAt(cx, cy, false, true) ??
      ctx.graph.hitTestOpenContainer(cx, cy, canvasRootId(ctx.graph, ctx.state))
    if (hit) {
      if (!ctx.state.selectedIds.has(hit.id)) {
        select([hit.id])
        enterContainerOf(hit.id)
      }
    } else if (!keepSelectionOnMiss) {
      clearSelection()
    }
    return hit
  }

  const overlayActions = createSelectionOverlayActions(ctx)

  function getSelectedNodes() {
    const nodes = []
    for (const id of ctx.state.selectedIds) {
      const node = ctx.graph.getNode(id)
      if (node) nodes.push({ ...node })
    }
    return nodes
  }

  function getSelectedNode() {
    if (ctx.state.selectedIds.size !== 1) return undefined
    const id = ctx.state.selectedIds.values().next().value as string
    const node = ctx.graph.getNode(id)
    return node ? { ...node } : undefined
  }

  function getLayerTree() {
    return ctx.graph.flattenTree(ctx.state.currentPageId)
  }

  return {
    select,
    clearSelection,
    selectAll,
    selectInverse,
    validateEnteredContainer,
    enterContainer,
    enterContainerOf,
    exitContainers,
    selectChildren,
    selectParent,
    selectNextSibling: () => selectSibling(1),
    selectPreviousSibling: () => selectSibling(-1),
    hitTestAtPoint,
    selectAtPoint,
    ...overlayActions,
    getSelectedNodes,
    getSelectedNode,
    getLayerTree
  }
}

/** A point no layer holds: where a click falls on a layer that cannot be drawn. */
const NOWHERE: Vector = { x: Number.NaN, y: Number.NaN }

/**
 * How a Motion timeline's `view` places layers for the hit test: a click on a layer, or on a
 * layer inside one, that the timeline draws elsewhere is taken back to the same spot of it at
 * rest, its size included, so edges map to edges. The hit test then meets every layer where it is
 * drawn, in the order they are drawn: one moved away leaves what it covered to be clicked, one
 * moved over another is hit above it, and one shrunk takes its old area with it.
 */
/**
 * Where a point across a layer's drawn size falls across its own size: inside, edges map to
 * edges; outside, it stays as far beyond the nearer edge, so a click's tolerance is the same in
 * canvas units however the timeline resized the layer.
 */
function restingAlong(at: number, drawnSize: number, size: number): number {
  if (at < 0) return at
  if (at > drawnSize) return size + at - drawnSize
  return drawnSize ? (at * size) / drawnSize : at
}

export function drawnPoints(graph: SceneGraph, view: MotionView): DrawnPoint {
  const drawn = createSceneGeometry(graph, null, view)
  const moved = new Map<string, boolean>()
  /** Whether the timeline draws the layer, or a layer holding it, away from where it rests. */
  const movedByView = (node: SceneNode): boolean => {
    let known = moved.get(node.id)
    if (known === undefined) {
      known = graph.closest(node.id, (each) => view.has(each.id)) !== undefined
      moved.set(node.id, known)
    }
    return known
  }
  return (node, point) => {
    if (!movedByView(node)) return point
    const local = drawn.toLocal(node, point)
    if (!local) return NOWHERE
    const box = drawn.node(node)
    const resting = {
      x: restingAlong(local.x, box.width, node.width),
      y: restingAlong(local.y, box.height, node.height)
    }
    return Matrix.mapPoint(getWorldMatrix(node, graph), resting)
  }
}
