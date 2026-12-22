import { downloadCloudDocument } from '@open-pencil/cloud/client'
import type { DocumentVersion } from '@open-pencil/cloud/contract'

import { createEditorStore, type EditorStore } from '@/app/editor/session'
import { storageFetch } from '@/app/integrations/storage/s3/fetch'
import { readFigBytes } from '@/app/tabs'

import { cloudShareTarget } from '../sharing/document'
import { updateVersionHistory, versionHistoryOf, type VersionHistory } from './state'

/** Each tab's preview download in flight, keyed by its document. */
const previewLoads = new Map<EditorStore, AbortController>()

function endPreview(history: VersionHistory) {
  previewLoads.get(history.store)?.abort()
  previewLoads.delete(history.store)
  const preview = history.preview
  if (!preview) return
  preview.store.preparationController.dispose()
  preview.store.dispose()
}

export function closeVersionHistory(store: EditorStore): void {
  const history = versionHistoryOf(store)
  if (!history) return
  endPreview(history)
  updateVersionHistory(history.store, null)
  history.store.setReadOnly(history.wasReadOnly)
}

/** Back to the document as it is now, keeping the history open. */
export function showCurrentVersion(store: EditorStore): void {
  const history = versionHistoryOf(store)
  if (!history) return
  endPreview(history)
  updateVersionHistory(history.store, { ...history, preview: null, opening: null, failed: false })
}

/**
 * Shows an earlier version where the document was, on the same page and at the same view where
 * the version has that page.
 */
export async function previewVersion(store: EditorStore, version: DocumentVersion): Promise<void> {
  const history = versionHistoryOf(store)
  const binding = history?.store.getStorageBinding()
  const target = binding && cloudShareTarget(binding)
  if (!history || !target) return
  if (version.current) {
    showCurrentVersion(store)
    return
  }
  previewLoads.get(history.store)?.abort()
  const load = new AbortController()
  previewLoads.set(history.store, load)
  updateVersionHistory(history.store, { ...history, opening: version.id, failed: false })
  const document = history.store
  let preview: EditorStore
  try {
    const { document: download } = await target.client.getDocumentVersion(
      target.documentId,
      version.id
    )
    const bytes = await downloadCloudDocument(download, storageFetch, { signal: load.signal })
    const name = document.state.documentName
    preview = createEditorStore(await readFigBytes(bytes, name, load.signal))
    preview.state.documentName = name
    preview.setReadOnly(true)
  } catch (error) {
    if (load.signal.aborted) return
    updateVersionHistory(history.store, { ...history, opening: null, failed: true })
    console.warn('[Cloud] Opening a version failed:', error)
    return
  }
  if (load.signal.aborted) {
    preview.dispose()
    return
  }
  previewLoads.delete(document)
  const current = versionHistoryOf(document)
  if (!current) {
    preview.dispose()
    return
  }
  endPreview(current)
  updateVersionHistory(document, {
    ...current,
    preview: { version, store: preview },
    opening: null
  })
  // The version still shows where the document's page is missing or does not open.
  void keepPlace(preview, document).catch(() => undefined)
}

/**
 * Once the version shows, it opens at the document's view, on the page in the same place in its
 * page list; a `.fig` read gives every page a new ID, so the place is what they share.
 */
async function keepPlace(preview: EditorStore, document: EditorStore) {
  const { currentPageId, panX, panY, zoom } = document.state
  const index = document.graph.getPages().findIndex((page) => page.id === currentPageId)
  const page = index === -1 ? undefined : preview.graph.getPages().at(index)
  const shown = page ?? preview.graph.getPages().at(0)
  if (!shown) return
  await preview.canvasReady
  // Reading a version leaves fonts and layout to the page shown, so even the page it opened on
  // is prepared, and without the document's page the version shows its first page as it is.
  await preview.switchPage(shown.id)
  // Another page switch meanwhile keeps its own view.
  if (shown !== page || preview.state.currentPageId !== page.id) return
  Object.assign(preview.state, { panX, panY, zoom })
  preview.requestRepaint()
}
