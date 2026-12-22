import { ref } from 'vue'

import { IS_BROWSER } from '@/constants'

import { readCloudCommunityLink, readCloudDocumentLink, readCloudLink } from '../links/read'
import { leftForCloudSignIn } from './pending-sign-in'

/** Whether this tab opened a Cloud document, gallery example, share link, or sign-in return. */
export function opensWithCloudDocument(): boolean {
  const address = new URL(globalThis.location.href)
  return (
    readCloudDocumentLink(address) !== null ||
    readCloudCommunityLink(address) !== null ||
    readCloudLink(address)?.kind === 'share' ||
    leftForCloudSignIn()
  )
}

/**
 * Whether the tab is still opening what it started with: a document or shared file its address
 * links to, or whatever a sign-in it comes back from was for. The window shows only that it is
 * opening until the document shows or nothing is left to open, so no empty editor or Home comes
 * first.
 */
export const openingCloudLink = ref(IS_BROWSER && opensWithCloudDocument())
