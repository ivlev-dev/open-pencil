import { createCloudAPIClient, downloadCloudDocument } from '@open-pencil/cloud/client'
import { messageStores } from '@open-pencil/vue/i18n'

import { storageFetch } from '@/app/integrations/storage/s3/fetch'
import { toast } from '@/app/shell/ui'
import { openFileInNewTab } from '@/app/tabs'

import type { CloudCommunityLink } from '../links/read'
import { normalizeCloudServerURL } from '../servers/address'
import { cloudFetch, discoverCloudServer } from '../sessions/connection'
import { setCommunityTab } from './state'

export type { CloudCommunityLink } from '../links/read'
export { cloudCommunityAddress, cloudCommunityTabs, setCommunityTab } from './state'
export { readCloudCommunityLink } from '../links/read'

/**
 * Opens a gallery document read-only in a tab of its own: the file as it is now, or the named
 * version the link asks for, with its images. The tab is a copy that never saves anywhere, and
 * it does not join the document's room, so it shows the document as published.
 */
export async function openCloudCommunityLink(link: CloudCommunityLink): Promise<void> {
  try {
    const url = normalizeCloudServerURL(link.server)
    if (!url) throw new TypeError('The link names no server')
    const discovery = await discoverCloudServer(url)
    const client = createCloudAPIClient(discovery.apiURL, { fetch: cloudFetch })
    const { document } = await client.getCommunityDocument(link.documentId, link.versionId)
    const bytes = await downloadCloudDocument(document, (input, init) => storageFetch(input, init))
    const store = await openFileInNewTab(
      new File([Uint8Array.from(bytes)], `${document.document.name}.fig`, {
        type: 'application/octet-stream'
      })
    )
    store.setReadOnly(true)
    setCommunityTab(store, link)
  } catch (error) {
    console.warn('[Cloud] Opening the community document failed:', error)
    toast.error(messageStores['cloud/editor'].get().communityLinkFailed)
  }
}
