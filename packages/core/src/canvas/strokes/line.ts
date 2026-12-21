import type { Canvas } from '@open-pencil/canvaskit'
import type { SceneNode, Stroke } from '@open-pencil/scene-graph'
import { collectArrowEndpoints } from '@open-pencil/scene-graph/arrow-caps'
import type { Color } from '@open-pencil/scene-graph/primitives'

import type { SkiaRenderer } from '#core/canvas/renderer/skia'
import {
  configureStrokePaint,
  drawArrowHeads,
  normalizeDashPattern
} from '#core/canvas/strokes/draw'
import { lineStrokePath } from '#core/canvas/strokes/stroke-geometry'

import { sideDashSpans } from './sides'

/**
 * Strokes a LINE as Figma does: to one side of the line whatever the alignment, with its caps and
 * heads inside its length, and its dashes stretched to whole periods like a rectangle's side.
 */
export function drawLineStroke(
  r: SkiaRenderer,
  canvas: Canvas,
  node: SceneNode,
  stroke: Stroke,
  color: Color
): void {
  const cap = stroke.cap ?? node.strokeCap
  const { network, from, to } = lineStrokePath(node, stroke.weight, cap)
  const length = Math.hypot(to.x - from.x, to.y - from.y)
  const pattern = normalizeDashPattern(stroke.dashPattern)
  const spans = pattern.length > 0 ? sideDashSpans(length, pattern) : [[0, length]]

  configureStrokePaint(r, node, stroke, color)
  r.strokePaint.setPathEffect(null)
  const at = (distance: number) => (length > 0 ? distance / length : 0)
  for (const [start, end] of spans) {
    canvas.drawLine(
      from.x + (to.x - from.x) * at(start),
      from.y + (to.y - from.y) * at(start),
      from.x + (to.x - from.x) * at(end),
      from.y + (to.y - from.y) * at(end),
      r.strokePaint
    )
  }
  const heads = collectArrowEndpoints(network, cap)
  drawArrowHeads(r, canvas, heads, stroke.weight, color, stroke.opacity)
}
