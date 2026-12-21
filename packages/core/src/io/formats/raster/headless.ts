import type { CanvasKit } from '@open-pencil/canvaskit'
import type { ColorProfile, SceneGraph } from '@open-pencil/scene-graph'

import type { SkiaRenderer } from '#core/canvas'
import { graphVersion } from '#core/canvas/renderer/graph-version'
import { createOffscreenRenderer } from '#core/canvas/renderer/offscreen'
import { getCanvasKit } from '#core/canvaskit'
import { withTextInkMeasurer } from '#core/text/ink'

import { graphImagesVersion, type ExportFormat } from './render'
import { renderNodesToImageAsync } from './render/async'
import { renderCoverAsync, renderThumbnailAsync } from './thumbnail'

let cachedRenderer: Promise<SkiaRenderer> | null = null
/** The headless export holding the renderer, which the next one waits for. */
let exporting: Promise<unknown> = Promise.resolve()

/**
 * The one headless renderer a process keeps, fonts loaded: every renderer registers its own font
 * provider, which holds a copy of each font loaded after it, so a second one doubles that memory.
 * It keeps paths by layer id, which another document's layers share, so a caller measuring a
 * different document clears `nodePaths` and calls `invalidateAllPictures()` first, as
 * `headlessRenderNodes` does.
 */
export async function headlessRenderer(): Promise<SkiaRenderer> {
  return (await getRenderer()).renderer
}

async function getRenderer(): Promise<{ ck: CanvasKit; renderer: SkiaRenderer }> {
  const ck = await getCanvasKit()
  // Callers that arrive together share one renderer rather than each making their own.
  cachedRenderer ??= createRenderer(ck).catch((error: unknown) => {
    cachedRenderer = null
    throw error
  })
  return { ck, renderer: await cachedRenderer }
}

async function createRenderer(ck: CanvasKit): Promise<SkiaRenderer> {
  const renderer = await createOffscreenRenderer(ck)
  if (!renderer) throw new Error('Failed to create CanvasKit surface')
  renderer.viewportWidth = 1
  renderer.viewportHeight = 1
  return renderer
}

/**
 * Runs `job` with the headless renderer to itself, after the exports before it finish, and clear
 * of what they drew: the renderer keeps paths and pictures by layer id, which layers of another
 * document can share, such as two copies read from one file. An export that prepared or drew
 * while another one did could draw that one's shapes.
 */
export function withHeadlessExport<T>(
  job: (renderer: SkiaRenderer, ck: CanvasKit) => Promise<T>
): Promise<T> {
  const run = exporting.then(async () => {
    const { ck, renderer } = await getRenderer()
    renderer.nodePaths.clear()
    renderer.invalidateAllPictures()
    return job(renderer, ck)
  })
  exporting = run.catch(() => undefined)
  return run
}

interface HeadlessGraphSync {
  graph: SceneGraph
  version: number
  images: string
}

const syncedGraphs = new WeakMap<SkiaRenderer, HeadlessGraphSync>()

/**
 * Runs `job` with the headless renderer to itself and keeps what it recorded from `graph` while
 * the document stays as it was: paths, pictures, text shapings, and layout, which an export of
 * the same unchanged document would otherwise build again. Any change to the graph, or another
 * graph, drops them first as `withHeadlessExport` does.
 */
function withHeadlessGraphExport<T>(
  graph: SceneGraph,
  job: (renderer: SkiaRenderer, ck: CanvasKit) => Promise<T>
): Promise<T> {
  const run = exporting.then(async () => {
    const { ck, renderer } = await getRenderer()
    const version = graphVersion(graph)
    const images = graphImagesVersion(graph)
    const synced = syncedGraphs.get(renderer)
    if (
      !synced ||
      synced.graph !== graph ||
      synced.version !== version ||
      synced.images !== images
    ) {
      renderer.nodePaths.clear()
      renderer.invalidateAllPictures()
      renderer.images.cache.clear()
      renderer.images.memoryGraph = graph
      syncedGraphs.set(renderer, { graph, version, images })
    }
    try {
      return await job(renderer, ck)
    } finally {
      const current = syncedGraphs.get(renderer)
      if (current?.graph === graph) {
        current.version = graphVersion(graph)
        current.images = graphImagesVersion(graph)
      }
    }
  })
  exporting = run.catch(() => undefined)
  return run
}

export async function headlessRenderNodes(
  graph: SceneGraph,
  pageId: string,
  nodeIds: string[],
  options: {
    scale?: number
    format?: ExportFormat
    quality?: number
    trimTransparent?: boolean
    useAbsoluteBounds?: boolean
    colorSpace?: ColorProfile
    time?: number
    supersample?: number
  } = {}
): Promise<Uint8Array<ArrayBuffer> | null> {
  return withHeadlessGraphExport(graph, async (renderer, ck) => {
    await renderer.prepareForExport(graph, pageId, nodeIds)
    // An export takes a text by its ink, as Figma's do.
    return withTextInkMeasurer(
      (node) => renderer.measureTextInk(node),
      () =>
        renderNodesToImageAsync(ck, renderer, graph, pageId, nodeIds, {
          scale: options.scale ?? 1,
          format: options.format ?? 'PNG',
          quality: options.quality,
          trimTransparent: options.trimTransparent,
          useAbsoluteBounds: options.useAbsoluteBounds,
          colorSpace: options.colorSpace,
          time: options.time,
          supersample: options.supersample
        })
    )
  })
}

/**
 * Draws part of `pageId` headless with `draw`, once the fonts of `nodeIds`, by default everything
 * on the page, are loaded and text ink is measured as the editor measures it.
 */
function headlessDrawPage(
  graph: SceneGraph,
  pageId: string,
  nodeIds: readonly string[] | undefined,
  draw: (
    ck: CanvasKit,
    renderer: SkiaRenderer
  ) => Promise<Uint8Array<ArrayBuffer> | null> | Uint8Array<ArrayBuffer> | null
): Promise<Uint8Array<ArrayBuffer> | null> {
  return withHeadlessGraphExport(graph, async (renderer, ck) => {
    await renderer.prepareForExport(graph, pageId, [
      ...(nodeIds ?? graph.getNode(pageId)?.childIds ?? [])
    ])
    return withTextInkMeasurer(
      (node) => renderer.measureTextInk(node),
      () => draw(ck, renderer)
    )
  })
}

export function headlessRenderThumbnail(
  graph: SceneGraph,
  pageId: string,
  width: number,
  height: number,
  nodeIds?: readonly string[]
): Promise<Uint8Array<ArrayBuffer> | null> {
  return headlessImage(graph, pageId, width, height, nodeIds, 'thumbnail')
}

/** Draws a cover of `pageId` headless, as `renderCover` frames it: `nodeIds` alone, or the top of the page. */
export function headlessRenderCover(
  graph: SceneGraph,
  pageId: string,
  width: number,
  height: number,
  nodeIds?: readonly string[]
): Promise<Uint8Array<ArrayBuffer> | null> {
  return headlessImage(graph, pageId, width, height, nodeIds, 'cover')
}

function headlessImage(
  graph: SceneGraph,
  pageId: string,
  width: number,
  height: number,
  nodeIds: readonly string[] | undefined,
  kind: 'thumbnail' | 'cover'
): Promise<Uint8Array<ArrayBuffer> | null> {
  return headlessDrawPage(graph, pageId, nodeIds, (ck, renderer) =>
    kind === 'thumbnail'
      ? renderThumbnailAsync(ck, renderer, graph, pageId, width, height, 'contain', nodeIds)
      : renderCoverAsync(ck, renderer, graph, pageId, width, height, nodeIds)
  )
}
