import type { Canvas, Path } from '@open-pencil/canvaskit'
import type { SceneGraph, SceneNode, Stroke } from '@open-pencil/scene-graph'

import { makeBooleanOperationPath } from './boolean'
import { renderLeafWithEffects } from './effects'
import { paintFills } from './fills/paint'
import type { SkiaRenderer } from './renderer/skia'
import {
  configureStrokePaint,
  forVisibleStrokes,
  normalizeDashPattern,
  withStrokeDash
} from './strokes/draw'

/** Draws the operation's fills and strokes, without its effects. */
export function paintBooleanOperation(
  r: SkiaRenderer,
  canvas: Canvas,
  node: SceneNode,
  graph: SceneGraph,
  between?: () => void
): void {
  const path = makeBooleanOperationPath(r, node, graph)
  if (!path) return

  try {
    paintFills(r, node.fills, node, graph, () => canvas.drawPath(path, r.fillPaint))
    between?.()

    // Each stroke resolves its own binding and shader, with its cap, join, and dash, as a shape's.
    forVisibleStrokes(r, node, graph, (stroke, color) => {
      configureStrokePaint(r, node, stroke, color)
      withStrokeDash(r, normalizeDashPattern(stroke.dashPattern), 0, () =>
        drawAlignedStroke(r, canvas, path, stroke)
      )
    })
  } finally {
    path.delete()
  }
}

function drawAlignedStroke(r: SkiaRenderer, canvas: Canvas, path: Path, stroke: Stroke): void {
  if (stroke.align === 'CENTER') {
    r.strokePaint.setStrokeWidth(stroke.weight)
    canvas.drawPath(path, r.strokePaint)
    return
  }
  const keptSide = stroke.align === 'INSIDE' ? r.ck.ClipOp.Intersect : r.ck.ClipOp.Difference
  canvas.save()
  canvas.clipPath(path, keptSide, true)
  r.strokePaint.setStrokeWidth(stroke.weight * 2)
  canvas.drawPath(path, r.strokePaint)
  canvas.restore()
}

/** Draws a boolean operation with its shadows: inner shadows sit over its fills, under strokes. */
export function renderBooleanOperation(
  r: SkiaRenderer,
  canvas: Canvas,
  node: SceneNode,
  graph: SceneGraph
): void {
  renderLeafWithEffects(r, canvas, node, graph, (inner) =>
    paintBooleanOperation(r, canvas, node, graph, inner)
  )
}
