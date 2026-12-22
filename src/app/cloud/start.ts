import { useLibraryService } from '@/app/libraries/service'

import { watchCloudComments } from './comments/sync'
import { watchCloudDocumentNotices } from './documents/notifications'
import type { SaveToCloud } from './drafts/save'
import { communityLibraryCatalog, workspaceLibraries } from './libraries'
import type { HandleAutomationRequest } from './pairing/run'
import { watchCloudRooms } from './rooms/live'
import { watchCloudAccountSwitches } from './sessions/forget'
import { startCloudSessions } from './sessions/startup'

/**
 * Starts Cloud sign-ins, links, live rooms, comments, document notifications, forgetting an
 * account another replaced, and the community gallery's libraries; returns what stops their
 * watchers.
 */
export function startCloud(options: {
  leaveLinkAddress(): Promise<unknown>
  saveTo: SaveToCloud
  handleAutomationRequest: HandleAutomationRequest
}): () => void {
  const stopRooms = watchCloudRooms()
  const stopComments = watchCloudComments()
  const stopAccountSwitches = watchCloudAccountSwitches()
  const stopNotices = watchCloudDocumentNotices()
  const libraries = useLibraryService()
  libraries.places.useWorkspaces(workspaceLibraries)
  libraries.places.useCommunity(communityLibraryCatalog())
  void startCloudSessions(options)
  return () => {
    stopRooms()
    stopComments()
    stopAccountSwitches()
    stopNotices()
  }
}
