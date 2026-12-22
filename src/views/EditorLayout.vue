<script setup lang="ts">
import { useEventListener } from '@vueuse/core'
import { defineAsyncComponent, onMounted, onScopeDispose, onUnmounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'

import { provideLibraryAssetSource } from '@open-pencil/vue/controls/library-assets'
import { useMessages } from '@open-pencil/vue/i18n'

import { setChatTransportOverride } from '@/app/ai/chat/transport-override'
import { aiSetupDialogOpen } from '@/app/ai/models/settings/onboarding/dialog'
import { exposeChatTransportOverride } from '@/app/browser-bridge'
import { promptCampaign } from '@/app/campaigns'
import { startCloud } from '@/app/cloud/integration'
import { useAutosaveFeedback } from '@/app/document/autosave/feedback'
import { closePrompt } from '@/app/document/close/prompt'
import { useDocumentCloseProtection } from '@/app/document/close/use'
import { openURLDialogOpen } from '@/app/document/io/url/state'
import { endRecoverySession, startRecoverySession } from '@/app/document/recovery/session'
import { provideEditorStore, useFollowingEditorStore } from '@/app/editor/active-store'
import {
  libraryBrowserRequest,
  libraryReviewRequest,
  publishLibraryDialogOpen,
  useLibraryService
} from '@/app/libraries'
import { watchLibraryMainComponents } from '@/app/libraries/main-component'
import { libraryManagerOpen, libraryManagerSection } from '@/app/libraries/manager'
import { watchLibraryUpdatesOnOpen } from '@/app/libraries/notice'
import { offerCrashReports } from '@/app/reports/crash'
import { reportDialogOpen } from '@/app/reports/state'
import { settingsDialogOpen } from '@/app/settings/dialog'
import { useAfterStartup } from '@/app/shell/after-startup'
import {
  forgetFrozenSession,
  rememberFrozenSession,
  restoreDiscardedSession
} from '@/app/shell/memory/discard'
import { followMemoryPressure, whenMemoryShort } from '@/app/shell/memory/pressure'
import { releaseRebuildableMemory } from '@/app/shell/memory/release'
import { commitFocusedField } from '@/app/shell/menu/save-actions'
import { leaveTab } from '@/app/shell/tab-leave'
import { useAppTheme } from '@/app/shell/theme'
import { toast } from '@/app/shell/ui'
import { useRestartApprovals } from '@/app/shell/updater/approvals'
import { scheduleStartupUpdateCheck } from '@/app/shell/updater/check'
import { useWebUpdates } from '@/app/shell/updater/web'
import { openSaveTo, saveToSession } from '@/app/storage/save-to/session'
import { activeTab, documentStores, prepareForReload } from '@/app/tabs'
import { usageStatsPrompt } from '@/app/telemetry'
import AppShell from '@/components/shell/AppShell.vue'
import AppToaster from '@/components/shell/AppToaster.vue'
import VoiceCallAudio from '@/components/voice-call/VoiceCallAudio.vue'
import { IS_BROWSER } from '@/constants'

// Settings, the AI and library dialogs, and the small occasional dialogs load the first time one
// opens; each group shares one lazy chunk.
const loadSettingsDialog = () => import('./lazy-dialogs/settings')
const loadLibraryDialogs = () => import('./lazy-dialogs/library')
const loadMiscDialogs = () => import('./lazy-dialogs/misc')
const CampaignPromptHost = defineAsyncComponent(() =>
  loadMiscDialogs().then((module) => module.CampaignPromptHost)
)
const OpenURLDialog = defineAsyncComponent(() =>
  loadMiscDialogs().then((module) => module.OpenURLDialog)
)
const UnsavedChangesDialog = defineAsyncComponent(() =>
  loadMiscDialogs().then((module) => module.UnsavedChangesDialog)
)
const LibraryBrowserDialog = defineAsyncComponent(() =>
  loadLibraryDialogs().then((module) => module.LibraryBrowserDialog)
)
const LibraryManagerDialog = defineAsyncComponent(() =>
  loadLibraryDialogs().then((module) => module.LibraryManagerDialog)
)
const PublishLibraryDialog = defineAsyncComponent(() =>
  loadLibraryDialogs().then((module) => module.PublishLibraryDialog)
)
const LibraryUpdateReviewDialog = defineAsyncComponent(() =>
  loadLibraryDialogs().then((module) => module.LibraryUpdateReviewDialog)
)
const ReportDialogHost = defineAsyncComponent(() =>
  loadMiscDialogs().then((module) => module.ReportDialogHost)
)
const SaveToHost = defineAsyncComponent(() => loadMiscDialogs().then((module) => module.SaveToHost))
const AISetupDialog = defineAsyncComponent(() =>
  loadMiscDialogs().then((module) => module.AISetupDialog)
)
const SettingsDialog = defineAsyncComponent(() =>
  loadSettingsDialog().then((module) => module.SettingsDialog)
)
const CloudHosts = defineAsyncComponent(() =>
  import('@/components/cloud/integration').then((module) => module.CloudHosts)
)
const cloudHostsMounted = useAfterStartup()
let disposed = false
const UsageStatsPrompt = defineAsyncComponent(() =>
  loadMiscDialogs().then((module) => module.UsageStatsPrompt)
)

/** Mounts an overlay with its first opening and keeps it afterwards, so closing still animates. */
function mountOnceOpen(source: () => unknown) {
  const mounted = ref(Boolean(source()))
  watch(
    source,
    (value) => {
      if (value) mounted.value = true
    },
    { immediate: true }
  )
  return mounted
}

const settingsMounted = mountOnceOpen(() => settingsDialogOpen.value)
const aiSetupMounted = mountOnceOpen(() => aiSetupDialogOpen.value)
const saveToMounted = mountOnceOpen(() => saveToSession.value !== null)
const unsavedMounted = mountOnceOpen(() => closePrompt.value !== null)
const openURLMounted = mountOnceOpen(() => openURLDialogOpen.value)
const libraryManagerMounted = mountOnceOpen(() => libraryManagerOpen.value)
const libraryBrowserMounted = mountOnceOpen(() => libraryBrowserRequest.value !== null)
const publishLibraryMounted = mountOnceOpen(() => publishLibraryDialogOpen.value)
const libraryReviewMounted = mountOnceOpen(() => libraryReviewRequest.value !== null)
const usageStatsMounted = mountOnceOpen(() => usageStatsPrompt.value !== null)
const campaignMounted = mountOnceOpen(() => promptCampaign.value !== null)
const reportMounted = mountOnceOpen(() => reportDialogOpen.value)

/**
 * The editor app around its workspace: the services that run while it is open, such as Cloud
 * sessions, autosave, recovery, updates, and sync, and the dialogs any of its views can open.
 */
const updates = useMessages('updates')
const router = useRouter()
if (IS_BROWSER) exposeChatTransportOverride(setChatTransportOverride)

provideEditorStore(useFollowingEditorStore())
provideLibraryAssetSource(useLibraryService().assetSource)
onScopeDispose(watchLibraryUpdatesOnOpen())
onScopeDispose(watchLibraryMainComponents())
useAppTheme()
useDocumentCloseProtection()
useAutosaveFeedback()
useRestartApprovals()
useWebUpdates()
startRecoverySession()
// The tab left commits what is typed and closes what floats over the page, before another tab's
// workspace replaces it.
watch(() => activeTab.value?.id, leaveTab, { flush: 'sync' })
// Memory the system runs short of goes back from what the open documents can rebuild.
followMemoryPressure()
onScopeDispose(whenMemoryShort(() => releaseRebuildableMemory(documentStores())))
// A page in the back may be frozen and then discarded without being told. Unsaved edits are
// copied for recovery as it is hidden, while the copy can still finish; a frozen page's storage
// callbacks may never run. At the freeze itself only what runs at once is left: what can be
// rebuilt goes, so the page weighs less, and the tab remembers this session to reopen.
useEventListener(document, 'visibilitychange', () => {
  if (document.visibilityState === 'hidden') void prepareForReload()
})
useEventListener(document, 'freeze', () => {
  releaseRebuildableMemory(documentStores())
  rememberFrozenSession()
})
useEventListener(document, 'resume', forgetFrozenSession)
// A page the browser discarded comes back with the unsaved work it froze with.
void restoreDiscardedSession().catch((error: unknown) => {
  console.warn('[Memory] Could not reopen the work of a discarded page', error)
})
useEventListener(window, 'pagehide', () => {
  // A field still being typed in, such as a slide's notes, writes what it shows first.
  commitFocusedField()
  void prepareForReload()
  endRecoverySession()
})
// A page restored from the back/forward cache runs on in the session it had.
useEventListener(window, 'pageshow', (event) => {
  if (event.persisted) startRecoverySession()
})

onMounted(() => {
  toast.setupGlobalErrorHandler()
  void offerCrashReports()
  void scheduleStartupUpdateCheck(updates)
  void import('@/app/storage/sync')
    .then(({ kickSyncEngine }) => {
      if (!disposed) kickSyncEngine()
      return undefined
    })
    .catch((error: unknown) => {
      console.warn('[Sync] Could not start storage sync', error)
    })
  onUnmounted(
    startCloud({
      leaveLinkAddress: () => router.isReady().then(() => router.replace('/')),
      saveTo: (store, serverId) => openSaveTo(store, { profileId: serverId }),
      handleAutomationRequest: async (store, command, args, signal) => {
        const { createAutomationCommandHandlers, makeFigmaFromStore } =
          await import('@/app/automation/bridge/lazy')
        return createAutomationCommandHandlers(makeFigmaFromStore).handleRequest(
          store,
          command,
          args,
          signal
        )
      }
    })
  )
  // Signing in to a Cloud plan with AI sets the models up, so nobody has to choose one.
  let stopCloudAISetup: (() => void) | undefined
  void import('@/app/ai/providers/openpencil/setup')
    .then(({ watchCloudAISetup }) => {
      if (!disposed) stopCloudAISetup = watchCloudAISetup()
      return undefined
    })
    .catch((error: unknown) => {
      console.warn('[Cloud] Could not watch Cloud AI setup', error)
    })
  onScopeDispose(() => {
    disposed = true
    stopCloudAISetup?.()
  })
})
</script>

<template>
  <AppShell>
    <RouterView />
  </AppShell>
  <SettingsDialog v-if="settingsMounted" />
  <AISetupDialog v-if="aiSetupMounted" />
  <SaveToHost v-if="saveToMounted" />
  <CloudHosts v-if="cloudHostsMounted" />
  <UnsavedChangesDialog v-if="unsavedMounted" />
  <OpenURLDialog v-if="openURLMounted" />
  <LibraryManagerDialog
    v-if="libraryManagerMounted"
    v-model="libraryManagerOpen"
    :initial-section="libraryManagerSection"
  />
  <LibraryBrowserDialog v-if="libraryBrowserMounted" />
  <PublishLibraryDialog v-if="publishLibraryMounted" />
  <LibraryUpdateReviewDialog v-if="libraryReviewMounted" />
  <UsageStatsPrompt v-if="usageStatsMounted" />
  <CampaignPromptHost v-if="campaignMounted" />
  <ReportDialogHost v-if="reportMounted" />
  <AppToaster />
  <VoiceCallAudio />
</template>
