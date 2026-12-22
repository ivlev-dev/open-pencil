import { onMounted, onScopeDispose, ref, watch } from 'vue'

import { useActiveEditorStoreRef } from '@/app/editor/active-store'
import { IS_BROWSER, IS_TAURI } from '@/constants'

/** Longest a page without a canvas waits for startup work before optional UI mounts. */
const STARTUP_FALLBACK_MS = 6_000
/** Longest idle wait for optional UI once a canvas or page has shown. */
const STARTUP_IDLE_TIMEOUT_MS = 1_200

/**
 * Becomes true once the editor has presented its first canvas, or once a page without a canvas
 * (such as Home) has loaded. Optional Cloud overlays and secondary UI wait on it so their chunks
 * do not compete with a document's first draw.
 */
export function useAfterStartup() {
  const ready = ref(false)
  if (!IS_BROWSER && !IS_TAURI) {
    ready.value = true
    return ready
  }
  let timer: number | undefined
  let idle: number | undefined
  const finish = () => {
    if (ready.value) return
    ready.value = true
    if (timer !== undefined) window.clearTimeout(timer)
    if (idle !== undefined && typeof cancelIdleCallback === 'function') cancelIdleCallback(idle)
  }
  const scheduleIdle = () => {
    if (ready.value) return
    if (typeof requestIdleCallback === 'function') {
      idle = requestIdleCallback(finish, { timeout: STARTUP_IDLE_TIMEOUT_MS })
    } else {
      window.setTimeout(finish, 0)
    }
  }
  const active = useActiveEditorStoreRef()
  const stopStore = watch(
    active,
    (store) => {
      if (!store) return
      void store.canvasReady.then(() => {
        if (active.value === store) scheduleIdle()
        return undefined
      })
    },
    { immediate: true }
  )
  const checkPage = () => {
    if (!document.querySelector('[data-test-id="canvas-element"]')) scheduleIdle()
  }
  onMounted(() => {
    timer = window.setTimeout(finish, STARTUP_FALLBACK_MS)
    if (document.readyState === 'complete') checkPage()
    else window.addEventListener('load', checkPage, { once: true })
  })
  onScopeDispose(() => {
    stopStore()
    window.removeEventListener('load', checkPage)
    if (timer !== undefined) window.clearTimeout(timer)
    if (idle !== undefined && typeof cancelIdleCallback === 'function') cancelIdleCallback(idle)
  })
  return ready
}
