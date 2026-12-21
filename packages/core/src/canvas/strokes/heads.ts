import type { EmbindEnumEntity, Path } from '@open-pencil/canvaskit'
import {
  arrowLinesSegments,
  circleCapRadius,
  diamondCapPoints,
  equilateralArrowPoints,
  triangleCapPoints
} from '@open-pencil/scene-graph/arrow-caps'
import type { ArrowEndpoint } from '@open-pencil/scene-graph/arrow-caps'
import type { Vector } from '@open-pencil/scene-graph/primitives'

import type { SkiaRenderer } from '#core/canvas/renderer/skia'

export function getStrokeCapEntity(r: SkiaRenderer, cap: string | undefined): EmbindEnumEntity {
  switch (cap) {
    case 'ROUND':
      return r.ck.StrokeCap.Round
    case 'SQUARE':
      return r.ck.StrokeCap.Square
    default:
      return r.ck.StrokeCap.Butt
  }
}

export function getStrokeJoinEntity(r: SkiaRenderer, join: string | undefined): EmbindEnumEntity {
  switch (join) {
    case 'ROUND':
      return r.ck.StrokeJoin.Round
    case 'BEVEL':
      return r.ck.StrokeJoin.Bevel
    default:
      return r.ck.StrokeJoin.Miter
  }
}

/**
 * A stroke's dashes as CanvasKit takes them, or none for a solid line. Lengths that are all zero,
 * negative, or not finite make no dash: Skia refuses them, and the line is drawn solid. Skia reads
 * lengths as 32-bit floats, in which a tiny one is zero and a huge sum is infinite.
 */
export function normalizeDashPattern(dash: readonly number[] | undefined): number[] {
  if (!dash || dash.length === 0) return []
  // Figma permits odd-length alternating patterns; CanvasKit requires the
  // on/off interval list to contain a pair for every cycle.
  const pattern = dash.length % 2 === 0 ? [...dash] : [...dash, ...dash]
  const period = pattern.reduce((sum, length) => Math.fround(sum + Math.fround(length)), 0)
  if (!Number.isFinite(period) || period <= 0 || pattern.some((length) => length < 0)) return []
  return pattern
}

/** The outline a polygonal head fills: a triangle, an equilateral arrow, or a diamond. */
export function polygonPath(r: SkiaRenderer, points: readonly Vector[]): Path {
  const builder = new r.ck.PathBuilder()
  points.forEach((point, index) =>
    index === 0 ? builder.moveTo(point.x, point.y) : builder.lineTo(point.x, point.y)
  )
  builder.close()
  return builder.detachAndDelete()
}

/** The corners of each head drawn as a polygon, from its tip, direction, and weight. */
const POLYGON_HEADS = {
  ARROW_EQUILATERAL: equilateralArrowPoints,
  TRIANGLE_FILLED: triangleCapPoints,
  DIAMOND_FILLED: diamondCapPoints
} satisfies Record<string, (x: number, y: number, angle: number, weight: number) => Vector[]>

/**
 * The filled outline of the head at `endpoint`. A line arrow's wings are one stroked path, so they
 * meet in a round join rather than overlapping at the tip.
 */
export function arrowHeadPath(
  r: SkiaRenderer,
  endpoint: ArrowEndpoint,
  weight: number
): Path | null {
  const { x, y, angle, cap } = endpoint
  if (cap === 'ARROW_LINES') {
    const [first, second] = arrowLinesSegments(x, y, angle, weight)
    const builder = new r.ck.PathBuilder()
    builder.moveTo(first.to.x, first.to.y)
    builder.lineTo(first.from.x, first.from.y)
    builder.lineTo(second.to.x, second.to.y)
    const wings = builder.detachAndDelete()
    const outline = wings.makeStroked({
      width: weight,
      cap: r.ck.StrokeCap.Round,
      join: r.ck.StrokeJoin.Round
    })
    wings.delete()
    return outline
  }
  if (cap === 'CIRCLE_FILLED') {
    const builder = new r.ck.PathBuilder()
    builder.addCircle(x, y, circleCapRadius(weight))
    return builder.detachAndDelete()
  }
  return polygonPath(r, POLYGON_HEADS[cap](x, y, angle, weight))
}
