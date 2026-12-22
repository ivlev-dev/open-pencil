import { useTimeoutFn } from '@vueuse/core'
import { watch } from 'vue'

import { activeTab } from '@/app/tabs/state'

import { refreshTabPreview } from './cover'

/** How long the tab in front rests after a change before its preview is drawn again. */
const PREVIEW_REST_MS = 1000

/**
 * Keeps each tab's preview current: the tab in front draws its cover again once it rests after a
 * change and its canvas's tiles hold the page, asking again until they do, and as it leaves the
 * front with a change not drawn yet, before it gives its renderer back.
 */
export function useTabPreviews(): void {
  const shownDocument = () => (activeTab.value?.kind === 'document' ? activeTab.value.store : null)
  const warn = (error: unknown) => {
    console.warn('[Tabs] Could not draw the tab preview', error)
  }

  const { start: refreshOnceRested } = useTimeoutFn(
    () => {
      const store = shownDocument()
      if (!store) return
      void refreshTabPreview(store).then((again) => {
        if (again) refreshOnceRested()
        return undefined
      }, warn)
    },
    PREVIEW_REST_MS,
    { immediate: false }
  )

  watch(
    () => {
      const store = shownDocument()
      return store ? [store, store.state.canvasVersion, store.state.currentPageId] : null
    },
    () => refreshOnceRested(),
    { immediate: true }
  )

  watch(
    shownDocument,
    (_, left) => {
      if (left) void refreshTabPreview(left).catch(warn)
    },
    { flush: 'sync' }
  )
}
