import type { CanvasKit } from '@open-pencil/canvaskit'
import type { SceneGraph } from '@open-pencil/scene-graph'
import { toExtendedSRGB } from '@open-pencil/scene-graph/color'
import type { VisualBounds } from '@open-pencil/scene-graph/geometry'

import type { SkiaRenderer } from '#core/canvas'
import {
  renderToBytes,
  renderToBytesAsync,
  type RasterTarget
} from '#core/io/formats/raster/surface'

function regionRasterTarget(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  graph: SceneGraph,
  pageId: string,
  bounds: VisualBounds,
  scale: number
): RasterTarget | null {
  const pixelW = Math.max(1, Math.round((bounds.maxX - bounds.minX) * scale))
  const pixelH = Math.max(1, Math.round((bounds.maxY - bounds.minY) * scale))
  if (!graph.getNode(pageId) || !Number.isFinite(pixelW * pixelH)) return null
  return {
    graph,
    pageId,
    width: pixelW,
    height: pixelH,
    setup: (canvas) => {
      const background = toExtendedSRGB(renderer.pageColor, graph.documentColorSpace)
      canvas.clear(ck.Color4f(background.r, background.g, background.b, 1))
      canvas.scale(scale, scale)
      canvas.translate(-bounds.minX, -bounds.minY)
    }
  }
}

/** Draws a page region with `renderer`; `region.ts` gives it a renderer of its own. */
export function drawRegionToImage(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  graph: SceneGraph,
  pageId: string,
  bounds: VisualBounds,
  scale: number
): Uint8Array<ArrayBuffer> | null {
  const target = regionRasterTarget(ck, renderer, graph, pageId, bounds, scale)
  return target ? renderToBytes(ck, renderer, target, { format: 'PNG', quality: 100 }) : null
}

/** Draws a page region as PNG without blocking the main thread on browser compression. */
export async function drawRegionToImageAsync(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  graph: SceneGraph,
  pageId: string,
  bounds: VisualBounds,
  scale: number
): Promise<Uint8Array<ArrayBuffer> | null> {
  const target = regionRasterTarget(ck, renderer, graph, pageId, bounds, scale)
  return target ? renderToBytesAsync(ck, renderer, target, { format: 'PNG', quality: 100 }) : null
}
