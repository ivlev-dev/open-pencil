import type { createFigDocumentSession, FigSessionCheckpoint, SavedVariant } from '@open-pencil/fig'
import type { SceneGraph } from '@open-pencil/scene-graph'

import { figArchive } from '#core/kiwi/fig/session/archive/access'
import type { FigReaderDiagnostic } from '#core/kiwi/fig/session/options'

/**
 * Per-graph reader state: the archive bytes, the live session or its checkpoint, and the
 * records that session skipped. Page population, diagnostics and recovery all read it.
 */
export interface ReaderState {
  /** The archive, until every page is in the graph and nothing is left to read from it. */
  bytes?: ArrayBuffer
  checkpoint?: FigSessionCheckpoint
  session?: ReturnType<typeof createFigDocumentSession>
  /** Records skipped by sessions this recovery state has opened. */
  diagnostics: FigReaderDiagnostic[]
  /** Every page is loaded and the reader released; only the diagnostics remain. */
  complete?: true
}

const states = new WeakMap<SceneGraph, ReaderState>()
/** Stops the population worker loading this graph's pages, while one does. */
const workerStops = new WeakMap<SceneGraph, () => void>()

/** The reader state of `graph`, when one is open. */
export function readerState(graph: SceneGraph): ReaderState | undefined {
  return states.get(graph)
}

/** Stops the population worker loading this graph's pages, as a reader on this thread does. */
export function stopReaderWorker(graph: SceneGraph): void {
  workerStops.get(graph)?.()
  workerStops.delete(graph)
}

/**
 * Registers how to stop the population worker loading `graph`'s pages. Both readers would name
 * the layers they build alike, so a reader opened on this thread stops the worker first.
 */
export function registerReaderWorkerStop(graph: SceneGraph, stop: () => void): void {
  workerStops.set(graph, stop)
}

export function registerReaderRecovery(
  graph: SceneGraph,
  bytes: ArrayBuffer,
  checkpoint: FigSessionCheckpoint
): void {
  states.set(graph, { bytes, checkpoint, diagnostics: [] })
}

export function registerReaderSession(
  bytes: ArrayBuffer,
  session: NonNullable<ReaderState['session']>,
  diagnostics: FigReaderDiagnostic[] = []
): void {
  states.set(session.graph, { bytes, session, diagnostics })
}

/** Records skipped while opening, recovering, or exporting this graph's document. */
export function readerDiagnostics(graph: SceneGraph): readonly FigReaderDiagnostic[] {
  return states.get(graph)?.diagnostics ?? []
}

export function isReaderPagePending(graph: SceneGraph, pageId: string): boolean {
  const state = states.get(graph)
  if (!state || state.complete) return false
  const session = state.session
  // A session answers from its pages; its checkpoint copies every record's layer and component.
  if (session) {
    const page = session.pages.find((candidate) => session.graphPageId(candidate.id) === pageId)
    return page !== undefined && !session.loadedPageIds.has(page.id)
  }
  const checkpoint = state.checkpoint
  const sourceId = checkpoint?.sources.find(([, graphId]) => graphId === pageId)?.[0]
  return sourceId !== undefined && !checkpoint?.loadedPageIds.includes(sourceId)
}

/**
 * The page holding a layer of the file while that page has not loaded, so a layer named by its
 * ID, as a link to it names it, is found by loading its page. A layer's ID is its record's GUID;
 * the archive answers which page holds it, in the reader's worker when there is one.
 */
export async function pendingReaderPageOfNode(
  graph: SceneGraph,
  nodeId: string
): Promise<string | null> {
  const archive = figArchive(graph)
  const checkpoint = readerCheckpoint(graph)
  if (!archive || !checkpoint || states.get(graph)?.complete) return null
  const [pageGuid] = await archive.recordPages([nodeId])
  const { figCheckpointRecords } = await import('@open-pencil/fig')
  const pageId = pageGuid ? figCheckpointRecords(checkpoint).get(pageGuid) : undefined
  return pageId && isReaderPagePending(graph, pageId) ? pageId : null
}

/** Where the reader stands: which records became which layers, and which pages it loaded. */
export function readerCheckpoint(graph: SceneGraph): FigSessionCheckpoint | undefined {
  const state = states.get(graph)
  return state?.session?.checkpoint() ?? state?.checkpoint
}

export function hasReaderSession(graph: SceneGraph): boolean {
  return states.has(graph)
}

/**
 * Drop the session and the archive once every page is in the graph, internal ones included, which
 * the first full save loads. The session keeps every record of the file decoded, which for a
 * large design kit is gigabytes, and no page is pending. The checkpoint stays: it says which
 * record each layer came from, which saving only the changed records still reads.
 */
export function releaseLoadedReader(state: ReaderState): void {
  const session = state.session
  if (!session?.pages.every((page) => session.loadedPageIds.has(page.id))) return
  state.checkpoint = session.checkpoint()
  state.session = undefined
  state.bytes = undefined
  state.complete = true
}

/**
 * Load the pages the editor never shows, such as Figma's internal canvas, into the document's own
 * graph, so a save no longer opens a second session to read them into its copy. Their layers
 * never draw and loading them is not an edit. Only a live session loads them: while a population
 * worker still fills the graph, a second session must not, and the export reads them as before.
 */
export function populateFigInternalPages(graph: SceneGraph): boolean {
  const state = states.get(graph)
  const session = state?.session
  if (!state || !session) return false
  let changed = false
  for (const page of session.pages) {
    if (!page.internalOnly || session.loadedPageIds.has(page.id)) continue
    graph.applyImportedStateDuring(() => session.loadPage(page.id))
    changed = true
  }
  releaseLoadedReader(state)
  return changed
}

/**
 * Whether a save still has pages to read from the archive, which it reads into a copy of the
 * document: a population worker still fills the graph, or a page is not loaded yet.
 */
export function hasPendingReaderPages(graph: SceneGraph): boolean {
  const state = states.get(graph)
  if (!state || state.complete) return false
  const session = state.session
  return !session || !session.pages.every((page) => session.loadedPageIds.has(page.id))
}

export function updateReaderRecovery(graph: SceneGraph, checkpoint: FigSessionCheckpoint): void {
  const state = states.get(graph)
  if (state && !state.session) state.checkpoint = checkpoint
}

export function releaseReaderRecovery(graph: SceneGraph): void {
  states.delete(graph)
  workerStops.delete(graph)
}

/**
 * Every variant of a component set the file holds, in saved order, when the graph lacks some: a
 * library set copied into the file keeps only the variants its instances use until another is
 * asked for. Empty when every variant is built.
 */
export function savedReaderVariants(graph: SceneGraph, setId: string): readonly SavedVariant[] {
  const state = states.get(graph)
  if (!state || state.complete) {
    return []
  }
  if (state.session) {
    return state.session.savedVariants(setId)
  }
  return state.checkpoint?.savedVariants?.find(([layerId]) => layerId === setId)?.[1] ?? []
}
