import { createHead } from '@unhead/vue/client'
import { createApp, nextTick } from 'vue'

import { RefusedEditError } from '@open-pencil/core'
import { messageStores } from '@open-pencil/vue/i18n'
import { createOpenOverlaysPlugin } from '@open-pencil/vue/lifecycle/overlays'

import './app.css'
import { createRetainedScopePlugin } from '@open-pencil/vue/lifecycle/retention'

import { recordRuntimeError } from '@/app/diagnostics'
import { preloadCanvasKit } from '@/app/editor/canvas/canvaskit'
import { preloadFonts } from '@/app/editor/fonts'
import { registerInterfaceFont } from '@/app/editor/fonts/interface'
import { reportErrorAction } from '@/app/reports/state'
import { observeBootErrors } from '@/app/shell/support/boot'
import { reportBootFailure } from '@/app/shell/support/gate'
import { toast } from '@/app/shell/ui'
import { IS_TAURI } from '@/constants'

import App from './App.vue'
import router from './router'

/**
 * Application entry, loaded by `main.ts` only after the support gate passes.
 * Keeping it behind a dynamic import means an unsupported engine never
 * evaluates the app bundle and can still show the gate's guidance.
 */
export async function boot(): Promise<void> {
  registerInterfaceFont()
  if (IS_TAURI) {
    // Desktop only: the native compressor and the `.fig` archive code it serves come with the
    // desktop graph, which a browser never needs at boot.
    const { installNativeFigArchives } = await import('@/app/document/io/native-fig')
    installNativeFigArchives()
  }
  if (import.meta.env.DEV) {
    // The development server's reload hook reaches the tabs and editor stores; a production page
    // has no Vite client to announce them, so it does not load that graph at boot.
    const { announceViteReloads } = await import('@/app/shell/reload/vite')
    announceViteReloads()
  }
  preloadCanvasKit()
  preloadFonts()
  const head = createHead()
  const app = createApp(App)
  const bootErrors = observeBootErrors(app)
  app
    .use(router)
    .use(head)
    .use(createRetainedScopePlugin())
    .use(createOpenOverlaysPlugin())
    .mount('#app')

  await router.isReady()
  await nextTick()
  const failure = bootErrors.stop()
  if (failure) {
    await reportBootFailure(failure.error)
    return
  }
  // Component errors after boot reach only this handler, not the window; keep them diagnosable.
  app.config.errorHandler = (error, _instance, info) => {
    // A panel's edit the document refuses, as a read-only one does, does nothing, as in Figma.
    if (error instanceof RefusedEditError) return
    recordRuntimeError(error, 'vue', info)
    console.error(error)
    // Official builds offer to report it; others keep it in the console and the diagnostics log.
    const report = reportErrorAction(error, 'vue')
    if (report) toast.error(messageStores.diagnostics.get().reportUnexpectedError, report)
  }
}
