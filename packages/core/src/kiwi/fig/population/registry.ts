import type { SceneGraph } from '@open-pencil/scene-graph'

import { releaseFigArchive } from '#core/kiwi/fig/session/archive/access'
import { releaseReaderRecovery } from '#core/kiwi/fig/session/document-state'

/**
 * The worker loading a document's `.fig` pages, and the request for its original archive: kept
 * here, apart from the worker client that uses them, so an editor pays for neither until a file
 * opened from `.fig` registers them.
 */
export interface FigPopulationWorker {
  /**
   * Loads a page in the worker. `onEnd` runs once its layers are all applied here or taken back,
   * which may be after an aborted call has rejected: the worker loads into its copy all the same.
   */
  populate: (pageId: string, signal?: AbortSignal, onEnd?: () => void) => Promise<boolean | null>
  /**
   * Builds components no page brought, such as variants of a set no instance uses, in the
   * worker: false when one needs a layer the user deleted, null when the worker cannot.
   */
  loadComponents: (componentIds: readonly string[], signal?: AbortSignal) => Promise<boolean | null>
  /**
   * Stop loading pages through the worker. The worker itself keeps serving the document's
   * archive until the document closes, which releases it with the archive.
   */
  terminate: () => void
  /** Stop the worker itself: the archive carries on from this thread's copy. */
  stop: () => void
}

export interface OriginalArchiveRequest {
  request: () => Promise<Uint8Array>
  valid: boolean
  unbind: () => void
}

const populationWorkers = new WeakMap<SceneGraph, FigPopulationWorker>()
const originalArchiveRequests = new WeakMap<SceneGraph, OriginalArchiveRequest>()

export function registerPopulationWorker(graph: SceneGraph, worker: FigPopulationWorker): void {
  populationWorkers.set(graph, worker)
}

export function populationWorkerFor(graph: SceneGraph): FigPopulationWorker | undefined {
  return populationWorkers.get(graph)
}

export function forgetPopulationWorker(graph: SceneGraph): void {
  populationWorkers.delete(graph)
}

export function registerOriginalArchiveRequestEntry(
  graph: SceneGraph,
  entry: OriginalArchiveRequest
): void {
  originalArchiveRequests.set(graph, entry)
}

export function originalArchiveRequestFor(graph: SceneGraph): OriginalArchiveRequest | undefined {
  return originalArchiveRequests.get(graph)
}

export function forgetOriginalArchiveRequest(graph: SceneGraph): void {
  originalArchiveRequests.delete(graph)
}

export function canUseFigPopulationWorker(graph: SceneGraph): boolean {
  return populationWorkers.has(graph)
}

export function createFigPopulationWorker(graph: SceneGraph): FigPopulationWorker | null {
  if (!canUseFigPopulationWorker(graph)) return null
  return populationWorkers.get(graph) ?? null
}

/**
 * Stops the reader worker a document opened with, as an abandoned page load does: the document
 * then loads its pages and writes its archive on this thread, from the copy it keeps. A reload
 * calls this before reading the file again, since a large document does not fit in a page twice.
 */
export function stopFigReaderWorker(graph: SceneGraph): void {
  populationWorkers.get(graph)?.stop()
  populationWorkers.delete(graph)
}

export function releaseFigPopulationWorker(graph: SceneGraph): void {
  releaseReaderRecovery(graph)
  populationWorkers.get(graph)?.terminate()
  populationWorkers.delete(graph)
  originalArchiveRequests.get(graph)?.unbind()
  originalArchiveRequests.delete(graph)
  releaseFigArchive(graph)
}
