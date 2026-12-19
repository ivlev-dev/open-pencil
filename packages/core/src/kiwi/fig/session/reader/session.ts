import type { createFigDocumentSession, FigSessionCheckpoint } from '@open-pencil/fig'
import type { SceneGraph } from '@open-pencil/scene-graph'

import {
  isReaderPagePending,
  readerState,
  releaseLoadedReader,
  stopReaderWorker,
  type ReaderState
} from '#core/kiwi/fig/session/document-state'
import { readerSessionOptions } from '#core/kiwi/fig/session/options'
import { figReaderRuntime } from '#core/kiwi/fig/session/reader/runtime'

type FigDocumentSession = ReturnType<typeof createFigDocumentSession>

export function populateFigPage(graph: SceneGraph, pageId: string): boolean {
  return isReaderPagePending(graph, pageId) ? recoverReaderPage(graph, pageId) : false
}

export function populateAllFigPages(graph: SceneGraph): boolean {
  let changed = false
  for (const page of graph.getPages()) {
    if (populateFigPage(graph, page.id)) changed = true
  }
  return changed
}

/**
 * Load the pages the document has not loaded into `target`, a copy of it, for an export. Returns
 * where that reader stands, which names the record each layer of the copy came from.
 */
export function populateReaderExport(
  source: SceneGraph,
  target: SceneGraph
): FigSessionCheckpoint | undefined {
  const state = readerState(source)
  if (!state || state.complete) return undefined
  const live = state.session
  // Every page is already in the graph the target was copied from.
  if (live?.pages.every((page) => live.loadedPageIds.has(page.id))) return undefined
  const checkpoint = live?.checkpoint() ?? state.checkpoint
  if (!checkpoint || !state.bytes) throw new Error('Missing reader checkpoint')
  const { createFigDocumentSession } = figReaderRuntime()
  const session = createFigDocumentSession(state.bytes, readerSessionOptions(state.diagnostics), {
    graph: target,
    checkpoint
  })
  // Export must include internal content too, not just the dependency closure needed
  // for visible pages. Loading happens on the isolated target, never the live graph.
  for (const page of session.pages) session.loadPage(page.id)
  return session.checkpoint()
}

/**
 * The live session on this thread, opened from the checkpoint. The worker stops loading first:
 * both readers would carry on from that checkpoint and give the layers they build the same IDs.
 */
function liveReaderSession(graph: SceneGraph, state: ReaderState): FigDocumentSession {
  stopReaderWorker(graph)
  if (!state.session) {
    if (!state.checkpoint || !state.bytes) throw new Error('Missing reader checkpoint')
    const { createFigDocumentSession } = figReaderRuntime()
    state.session = createFigDocumentSession(state.bytes, readerSessionOptions(state.diagnostics), {
      graph,
      checkpoint: state.checkpoint
    })
  }
  return state.session
}

export function recoverReaderPage(graph: SceneGraph, pageId: string): boolean {
  const state = readerState(graph)
  if (!state) throw new Error('No reader recovery state')
  if (state.complete) return false
  const session = liveReaderSession(graph, state)
  const page = session.pages.find((page) => session.graphPageId(page.id) === pageId)
  if (!page) throw new Error(`Unknown graph page ${pageId}`)
  const populated = !session.loadedPageIds.has(page.id)
  // The layers come from the opened file, as they do through the population worker's delta.
  graph.applyImportedStateDuring(() => session.loadPage(page.id))
  releaseLoadedReader(state)
  return populated
}

/**
 * Build variants `savedReaderVariants` names, from the opened file, as a page load would.
 * Returns whether they are built: none is when one of them needs a layer the user deleted. When
 * `accept` throws once they are built, the load is undone and the error rethrown.
 */
export function loadReaderVariants(
  graph: SceneGraph,
  variantIds: readonly string[],
  accept?: () => void
): boolean {
  const state = readerState(graph)
  if (!state || state.complete) {
    return false
  }
  const session = liveReaderSession(graph, state)
  return graph.applyImportedStateDuring(() => session.loadComponents(variantIds, accept))
}

/** `loadReaderVariants` for one variant, returning its layer once built. */
export function loadReaderVariant(graph: SceneGraph, variantId: string): string | undefined {
  // Built from the file, as a page loads, outside any edit open now, such as a script's tool
  // call: undoing that edit would remove the variant while the reader still counts it built.
  if (!graph.runOutsideEdits(() => loadReaderVariants(graph, [variantId]))) {
    return undefined
  }
  return readerState(graph)?.session?.layerOf(variantId)
}
