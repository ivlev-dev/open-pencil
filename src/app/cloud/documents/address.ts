import { cloudDocumentPath } from '@open-pencil/cloud/contract'

import type { EditorStore } from '@/app/editor/session'

import { isCloudBinding } from '../binding'
import { cloudCommunityAddress } from '../community/state'
import { isCloudSiteServer } from '../servers/store'
import { versionHistoryOf } from '../versions/state'

/**
 * What the tab of `store` has at its address: its Cloud document, and the version shown in place
 * of it, or the community gallery document it shows. Null for anything else, and for a document
 * of any server but the one serving this editor, whose address could not name it.
 */
export function cloudDocumentAddress(
  store: EditorStore
): { path: string; query: Record<string, string> } | null {
  const community = cloudCommunityAddress(store)
  if (community) return community
  const history = versionHistoryOf(store)
  const binding = (history?.store ?? store).getStorageBinding()
  if (!binding || !isCloudBinding(binding) || !binding.profileId) return null
  if (!isCloudSiteServer(binding.profileId)) return null
  const version = history?.preview?.version.id
  return { path: cloudDocumentPath(binding.documentId), query: version ? { version } : {} }
}
