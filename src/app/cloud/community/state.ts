import { shallowRef, watch } from 'vue'

import { cloudCommunityPath } from '@open-pencil/cloud/contract'

import type { EditorStore } from '@/app/editor/session'
import { allTabs, getTabForStore, onTabDocumentReplaced } from '@/app/tabs'

import type { CloudCommunityLink } from '../links/read'

/** Tabs showing a gallery document, by the link they opened, for the banner and the address. */
export const cloudCommunityTabs = shallowRef<ReadonlyMap<EditorStore, CloudCommunityLink>>(
  new Map()
)

/** What each gallery tab watches: the tab closing, and Save to moving it to a copy. */
const tabWatchers = new Map<EditorStore, () => void>()

export function setCommunityTab(store: EditorStore, link: CloudCommunityLink | null): void {
  const next = new Map(cloudCommunityTabs.value)
  if (link) {
    if (!tabWatchers.has(store)) {
      const closed = watch(allTabs, () => {
        if (!getTabForStore(store)) setCommunityTab(store, null)
      })
      // Save to moves the tab to the copy it wrote, which is the visitor's own to edit.
      const saved = watch(
        () => store.getStorageBinding(),
        (binding) => {
          if (!binding) return
          store.setReadOnly(false)
          setCommunityTab(store, null)
        }
      )
      tabWatchers.set(store, () => {
        closed()
        saved()
      })
    }
    next.set(store, link)
  } else {
    tabWatchers.get(store)?.()
    tabWatchers.delete(store)
    next.delete(store)
  }
  cloudCommunityTabs.value = next
}

// A tab that opens another file no longer shows the gallery document, nor keeps it read-only.
onTabDocumentReplaced((store) => {
  if (!cloudCommunityTabs.value.has(store)) return
  setCommunityTab(store, null)
  store.setReadOnly(false)
})

/**
 * The address of the gallery document in `store`, for the address bar: null for any other tab,
 * and for a document of any server but the one serving this editor, whose address could not name
 * it.
 */
export function cloudCommunityAddress(
  store: EditorStore
): { path: string; query: Record<string, string> } | null {
  const link = cloudCommunityTabs.value.get(store)
  if (!link || new URL(link.server).origin !== globalThis.location.origin) return null
  return {
    path: cloudCommunityPath(link.documentId),
    query: link.versionId ? { version: link.versionId } : {}
  }
}
