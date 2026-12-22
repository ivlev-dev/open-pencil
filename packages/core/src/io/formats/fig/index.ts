import type { SceneGraph } from '@open-pencil/scene-graph'

import type {
  ParseFigFileOptions,
  parseFigFile as ParseFigFile,
  parseFigFileInWorker as ParseFigFileInWorker,
  parseFigFileViaWorker as ParseFigFileViaWorker,
  readFigFile as ReadFigFile
} from './read'
import type { FigFileExtrasOptions } from './write'

export type { ParseFigFileOptions }
export async function parseFigFile(...args: Parameters<typeof ParseFigFile>) {
  const mod = await import('./read')
  return mod.parseFigFile(...args)
}
export async function readFigFile(...args: Parameters<typeof ReadFigFile>) {
  const mod = await import('./read')
  return mod.readFigFile(...args)
}
export async function parseFigFileInWorker(...args: Parameters<typeof ParseFigFileInWorker>) {
  const mod = await import('./read')
  return mod.parseFigFileInWorker(...args)
}
export async function parseFigFileViaWorker(...args: Parameters<typeof ParseFigFileViaWorker>) {
  const mod = await import('./read')
  return mod.parseFigFileViaWorker(...args)
}
export { madeDuplicateResourcesLocal } from './duplicate-resources'
// The export path pulls the raster/canvas graph for previews and text shaping, which opening a
// file never needs; the async writers load it on first use.
export {
  setFigCanvasCompressor,
  type FigCanvasCompressor,
  type FigCanvasParts
} from './export/compress'
export type { FigFileExtrasOptions }
export async function exportFigFile(
  sourceGraph: SceneGraph,
  options: FigFileExtrasOptions = {}
): Promise<Uint8Array> {
  const { exportFigFile: exportFile } = await import('./write')
  return exportFile(sourceGraph, options)
}
export async function exportFigFileStream(
  sourceGraph: SceneGraph,
  options: FigFileExtrasOptions = {}
): Promise<ReadableStream<Uint8Array>> {
  const { exportFigFileStream: exportStream } = await import('./write')
  return exportStream(sourceGraph, options)
}
export {
  documentThumbnailSubject,
  figThumbnailPageId,
  type ThumbnailSubject
} from './thumbnail-page'
export {
  isReaderPagePending as isFigPagePending,
  pendingReaderPageOfNode as pendingFigPageOfNode,
  readerDiagnostics
} from '#core/kiwi/fig/session/document-state'
export { populateFigPage, populateAllFigPages } from '#core/kiwi/fig/session/reader/session'
export { stopFigReaderWorker } from '#core/kiwi/fig/population/client'
