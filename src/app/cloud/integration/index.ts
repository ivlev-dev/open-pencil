/**
 * Everything the rest of the app uses from Cloud. A build with `VITE_OPENPENCIL_CLOUD=off`
 * resolves this module to `./off`, which offers the same names and does nothing, so Cloud's code
 * stays out of that build; app code outside Cloud's folders imports Cloud only from here.
 */
export {
  cloudAIAvailable,
  cloudAIIdentity,
  cloudAIClient,
  cloudAIWorkspaces,
  firstCloudAIWorkspace,
  cloudBillingURL,
  cloudMonthlyAllowance,
  cloudOwnsWorkspace,
  renewCloudAIToken,
  type CloudAIWorkspace
} from '../ai/access'
export { isCloudBinding } from '../binding'
import type {
  cloudSaveDestinations as CloudSaveDestinations,
  cloudUploadFailure as CloudUploadFailure
} from '../documents/save'
import type { openCloudShare as OpenCloudShare } from '../sharing/dialog'

/** Fetches the official community tour, loading the Cloud client only when asked. */
export async function fetchOfficialTour(): Promise<Uint8Array | null> {
  const { fetchOfficialTour: fetchTour } = await import('../community/tour')
  return fetchTour()
}
export { cloudDocumentAddress } from '../documents/address'
export { useHomeCloud } from '../home'
export { pairedWithAgent } from '../pairing/stored'
export { officialCloudSignedIn } from '../servers/official'
export { CLOUD_STORAGE_PROVIDER_ID } from '../constants'
export { openingCloudLink } from '../sessions/opening'
export {
  isVersionHistoryOpen,
  openVersionDialog,
  openVersionHistory,
  shownEditorStore,
  versionPreviewKey
} from '../versions/state'

import type { SaveToCloud, saveDocument as SaveDocument } from '../drafts/save'
import type { HandleAutomationRequest } from '../pairing/run'

/** This build has Cloud; whether it shows depends on the server's listing or a preview. */
export const CLOUD_INCLUDED: boolean = true

/** Loads the comment, room, account, and link watchers only when Cloud starts. */
export function startCloud(options: {
  leaveLinkAddress(): Promise<unknown>
  saveTo: SaveToCloud
  handleAutomationRequest: HandleAutomationRequest
}): () => void {
  let stop: (() => void) | undefined
  let cancelled = false
  void import('../start')
    .then(({ startCloud: run }) => {
      if (cancelled) return undefined
      stop = run(options)
      return stop
    })
    .catch((error: unknown) => {
      console.error('[Cloud] Could not start Cloud services', error)
    })
  return () => {
    cancelled = true
    stop?.()
  }
}

/** Saves the document where Cloud keeps it, for a Cloud document or a draft. */
export const saveDocument: typeof SaveDocument = (...args) =>
  import('../drafts/save').then((module) => module.saveDocument(...args))

/** The workspaces of every signed-in server, as places Save to can put a document. */
export const cloudSaveDestinations: typeof CloudSaveDestinations = () =>
  import('../documents/save').then((module) => module.cloudSaveDestinations())

/** Signs in to a server this app knows but is signed out of; false when there is none. */
export async function signInToSaveTo(): Promise<boolean> {
  const { signInToSaveTo: signIn } = await import('../documents/save')
  return signIn()
}

/** Why a document's first upload to a Cloud workspace failed, from the workspace's limits. */
export const cloudUploadFailure: typeof CloudUploadFailure = (...args) =>
  import('../documents/save').then((module) => module.cloudUploadFailure(...args))

/** Opens the open document's Cloud share dialog, as the mobile Share button does. */
export async function openCloudShare(...args: Parameters<typeof OpenCloudShare>): Promise<boolean> {
  const { openCloudShare: open } = await import('../sharing/dialog')
  return open(...args)
}
