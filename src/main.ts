import { reportBootFailure, runSupportGate } from '@/app/shell/support/gate'

// Keep this module free of the app bundle: it must evaluate on engines that
// cannot run the app so it can explain why (see src/app/shell/support/).
async function start(): Promise<void> {
  if (!(await runSupportGate())) return
  try {
    // A Cloud server's root welcomes visitors who are not signed in before loading the editor.
    if (__OPENPENCIL_CLOUD_SITE__) {
      const { enterCloudSite } = await import('@/app/cloud-portal/site')
      if (!(await enterCloudSite())) return
    }
    // Start CanvasKit's download while the app bundle loads; boot's load consumes the preloaded
    // binary. This module imports only the Wasm asset URL, not the app the support gate keeps off
    // unsupported engines. A failure here stays silent; boot's own load retries and reports it.
    void import('@/app/editor/canvas/preload').catch(() => undefined)
    const { boot } = await import('./boot')
    await boot()
  } catch (error) {
    await reportBootFailure(error)
  }
}

void start()
