import type { CanvasKit } from '@open-pencil/canvaskit'
import type { SceneGraph } from '@open-pencil/scene-graph'

import type { SkiaRenderer } from '#core/canvas'
import { nodesRasterTarget, type RenderOptions } from '#core/io/formats/raster/render'
import { drawRasterForEncoding } from '#core/io/formats/raster/surface'

/**
 * Draws and encodes `nodeIds` like `renderNodesToImage`, with browser PNG compression off the
 * main thread; awaits the encode after drawing so `withoutTextEdit` covers the drawing only.
 */
export async function renderNodesToImageAsync(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  graph: SceneGraph,
  pageId: string,
  nodeIds: string[],
  options: RenderOptions
): Promise<Uint8Array<ArrayBuffer> | null> {
  const quality = options.quality ?? (options.format === 'PNG' ? 100 : 90)
  const job = renderer.withoutTextEdit(() => {
    const target = nodesRasterTarget(ck, graph, pageId, nodeIds, options)
    if (!target) return null
    return drawRasterForEncoding(ck, renderer, target, {
      format: options.format,
      quality,
      trimTransparent: options.trimTransparent
    })
  })
  if (!job) return null
  return job.kind === 'encode' ? job.encode() : job.bytes
}
