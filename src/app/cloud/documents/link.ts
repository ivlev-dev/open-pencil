import { until, useSessionStorage } from '@vueuse/core'
import * as v from 'valibot'
import { ref, watch } from 'vue'

import { cloudDocumentURL } from '@open-pencil/cloud/contract'
import { messageStores } from '@open-pencil/vue/i18n'

import { useComments } from '@/app/comments/use'
import type { EditorStore } from '@/app/editor/session'
import { toast } from '@/app/shell/ui'
import { openStorageDocumentInNewTab } from '@/app/tabs'
import { IS_BROWSER } from '@/constants'

import { cloudSignedIn, signInToOpen } from '../connect/flow'
import type { CloudDocumentLink } from '../links/read'
import { cloudServerHost, normalizeCloudServerURL } from '../servers/address'
import { cloudServerForLink, findCloudServer } from '../servers/store'
import { cloudAPIClient, recheckedCloudConnection } from '../sessions/connection'
import { CLOUD_STORAGE_PROVIDER_ID } from '../sessions/token'
import { previewVersion } from '../versions/preview'
import { openVersionHistory, versionHistoryOf } from '../versions/state'

export { readCloudDocumentLink, type CloudDocumentLink } from '../links/read'

const linkSchema = v.object({
  documentId: v.string(),
  server: v.string(),
  versionId: v.nullable(v.string()),
  threadId: v.optional(v.nullable(v.string()), null)
})

/** How long an opened document's comments may take to arrive before its thread is given up on. */
const THREAD_WAIT_MS = 30_000

/** The link this tab is opening while it signs in, kept for the tab so it survives leaving. */
const stored = IS_BROWSER
  ? useSessionStorage<string | null>('open-pencil:cloud-document-link', null)
  : ref<string | null>(null)

/** Where links to the Cloud document in `store` go: its server. */
function linkTarget(store: EditorStore) {
  const binding = (versionHistoryOf(store)?.store ?? store).getStorageBinding()
  const server = binding?.profileId ? findCloudServer(binding.profileId) : null
  return binding && server ? { binding, server } : null
}

/** Whether versions of the document in `store` can be linked to. */
export function canLinkToVersions(store: EditorStore): boolean {
  return linkTarget(store) !== null
}

/** The link to copy for a version of the document in `store`, on its server's own editor. */
export function cloudVersionLinkURL(store: EditorStore, versionId: string): string | null {
  const target = linkTarget(store)
  if (!target) return null
  return cloudDocumentURL(target.server.url, target.binding.documentId, versionId)
}

/**
 * Opens a document link: the document in a tab, and the version in the history when the link
 * names one. Signed out, it signs in first and picks the link up again after. A server this app
 * never used is only named, not added, so a link alone never connects it anywhere new.
 */
export async function openCloudDocumentLink(link: CloudDocumentLink): Promise<void> {
  const messages = messageStores['cloud/editor'].get()
  const url = normalizeCloudServerURL(link.server)
  if (!url) {
    toast.error(messages.documentLinkFailed)
    return
  }
  const server = await cloudServerForLink(url)
  if (!server) {
    toast.error(messages.documentLinkUnknownServer({ host: cloudServerHost(url) }))
    return
  }
  const connection = await recheckedCloudConnection(server)
  if (connection.state === 'unreachable') {
    toast.error(messages.errorUnreachableHeading)
    return
  }
  if (connection.state !== 'signed-in' || !connection.discovery) {
    stored.value = JSON.stringify(link satisfies CloudDocumentLink)
    await signInToOpen(server.id)
    return
  }
  stored.value = null
  const client = cloudAPIClient(server, connection.discovery)
  // Its summary, not its file: one an app just created has no file until an editor saves it.
  const document = await client.getDocumentSummary(link.documentId).catch(() => null)
  if (!document) {
    toast.error(messages.documentLinkFailed)
    return
  }
  // Opening reports its own failure.
  const store = await openStorageDocumentInNewTab(
    {
      id: document.id,
      name: document.name,
      kind: document.kind,
      updatedAt: document.updatedAt,
      revision: document.currentRevisionId
    },
    {
      providerId: CLOUD_STORAGE_PROVIDER_ID,
      profileId: server.id,
      containerId: document.workspaceId
    }
  ).catch(() => null)
  if (store && link.threadId) await openThread(link.threadId)
  if (!store || !link.versionId) return
  const shown = await client.getDocumentVersion(document.id, link.versionId).catch(() => null)
  if (shown) {
    openVersionHistory(store)
    await previewVersion(store, shown.version)
  }
  if (!shown || versionHistoryOf(store)?.failed) toast.error(messages.versionFailed)
}

/** Opens a comment thread of the document just opened, once its comments arrive. */
async function openThread(threadId: string): Promise<void> {
  const comments = useComments()
  const arrived = await until(() =>
    comments.threads.value.some((thread) => thread.id === threadId)
  ).toBe(true, { timeout: THREAD_WAIT_MS })
  if (arrived) await comments.focusThread(threadId)
  else toast.error(messageStores['cloud/editor'].get().commentLinkFailed)
}

/** Drops a link kept while signing in, as when the tab opens with another one. */
export function forgetCloudDocumentLink(): void {
  stored.value = null
}

/** Opens the document link kept while signing in to `serverId`, if one was. */
export async function reopenCloudDocumentLink(serverId: string): Promise<void> {
  const parsed = v.safeParse(v.pipe(v.string(), v.parseJson(), linkSchema), stored.value ?? '')
  if (!parsed.success) return
  const url = normalizeCloudServerURL(parsed.output.server)
  if (url !== findCloudServer(serverId)?.url) return
  await openCloudDocumentLink(parsed.output)
}

/** Picks a document link back up once signing in for it finished. */
export function resumeCloudDocumentLink(): () => void {
  return watch(cloudSignedIn, (signedIn) => {
    if (signedIn) void reopenCloudDocumentLink(signedIn.serverId)
  })
}
