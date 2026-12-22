import { ref, shallowReactive, shallowRef } from 'vue'

import type { DocumentVersion } from '@open-pencil/cloud/contract'

import type { EditorStore } from '@/app/editor/session'

/** An earlier version shown in place of the document, in an editor of its own. */
export type VersionPreview = { version: DocumentVersion; store: EditorStore }

/**
 * A tab's open version history. The document is read-only while it is open, as in Figma; a
 * previewed version gets its own read-only editor, so the document and its room carry on beneath.
 */
export type VersionHistory = {
  store: EditorStore
  /** Whether the document was read-only before, as for a viewer, to put back on closing. */
  wasReadOnly: boolean
  preview: VersionPreview | null
  /** The version being opened for preview. */
  opening: string | null
  /** Whether the last preview could not be opened. */
  failed: boolean
}

const histories = shallowRef<ReadonlyMap<EditorStore, VersionHistory>>(new Map())

/** The version info dialog: naming the document as it is now, or editing a version's info. */
export type VersionDialog = { store: EditorStore; version: DocumentVersion | null }
export const versionDialog = shallowRef<VersionDialog | null>(null)
/** What the version info dialog's fields hold; each opening fills them from its version. */
export const versionDraft = ref({ name: '', description: '' })

/** Each document's history changes so far, here or anywhere the server says. */
const listRevisions = shallowReactive(new WeakMap<EditorStore, number>())

/** How often the history of the document `store` shows has changed, so its open list reloads. */
export function versionListRevision(store: EditorStore): number {
  return listRevisions.get(versionHistoryOf(store)?.store ?? store) ?? 0
}

/** The history of the document `store` shows changed, so its open list loads it again. */
export function versionsChanged(store: EditorStore): void {
  const document = versionHistoryOf(store)?.store ?? store
  listRevisions.set(document, (listRevisions.get(document) ?? 0) + 1)
}

export function updateVersionHistory(store: EditorStore, next: VersionHistory | null): void {
  const map = new Map(histories.value)
  if (next) map.set(store, next)
  else map.delete(store)
  histories.value = map
}

/** The open history that `store` is the document or the previewed version of. */
export function versionHistoryOf(store: EditorStore): VersionHistory | undefined {
  const own = histories.value.get(store)
  if (own) return own
  for (const history of histories.value.values()) {
    if (history.preview?.store === store) return history
  }
  return undefined
}

export function isVersionHistoryOpen(store: EditorStore): boolean {
  return versionHistoryOf(store) !== undefined
}

/** Opens the version info dialog, as Save to version history or a version's Edit version info. */
export function openVersionDialog(
  store: EditorStore,
  version: DocumentVersion | null = null
): void {
  versionDraft.value = { name: version?.name ?? '', description: version?.description ?? '' }
  versionDialog.value = { store: versionHistoryOf(store)?.store ?? store, version }
}

/** A key that changes whenever the tab of `store` shows another version or the document again. */
export function versionPreviewKey(store: EditorStore): string {
  return histories.value.get(store)?.preview?.version.id ?? ''
}

/** What the tab of `store` shows: the previewed version while there is one, else the document. */
export function shownEditorStore(store: EditorStore): EditorStore {
  return histories.value.get(store)?.preview?.store ?? store
}

export function openVersionHistory(store: EditorStore): void {
  if (histories.value.has(store)) return
  updateVersionHistory(store, {
    store,
    wasReadOnly: store.state.hostRestrictions.readOnly,
    preview: null,
    opening: null,
    failed: false
  })
  store.setReadOnly(true)
}
