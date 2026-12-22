import { withoutFragment } from 'ufo'

import type { CloudSocialProvider } from '@open-pencil/cloud/client'
import { cloudServerOrigin, type CloudDiscovery } from '@open-pencil/cloud/contract'

import { IS_TAURI } from '@/constants'

import { pendingCloudSignIn } from './pending-sign-in'

export { leftForCloudSignIn, takePendingCloudSignIn } from './pending-sign-in'

/**
 * How this app signs in to a server. A server sends people back only to its own editor, so a
 * browser on that address leaves for the server's pages and comes back to this tab; anything
 * else — the desktop app, another editor address — approves a code instead.
 */
export function cloudSignInRoute(discovery: CloudDiscovery): 'redirect' | 'device' {
  if (IS_TAURI) return 'device'
  return cloudServerOrigin(discovery) === globalThis.location.origin ? 'redirect' : 'device'
}

export type CloudSignInMethod = CloudSocialProvider | 'email'

function returnURL(): string {
  return withoutFragment(globalThis.location.href)
}

/**
 * Leaves for the server's sign-in pages, which handle two-step sign-in and approval too;
 * `takePendingCloudSignIn` picks the server up after the return.
 */
export async function redirectToCloudSignIn(
  serverId: string,
  discovery: CloudDiscovery,
  options: {
    /** How to sign in; the pages offer every way when none is chosen. */
    method?: CloudSignInMethod
    /** Leaves this page out of history, as one that showed nothing yet. */
    replace?: boolean
    /** Opens the sign-up page instead, for someone without an account yet. */
    page?: 'sign-in' | 'sign-up'
  } = {}
): Promise<void> {
  pendingCloudSignIn.value = serverId
  const provider = options.method === 'email' ? undefined : options.method
  const { cloudSignInURL } = await import('@open-pencil/cloud/client')
  const url = cloudSignInURL(discovery, returnURL(), provider, options.page)
  if (options.replace) globalThis.location.replace(url)
  else globalThis.location.assign(url)
}
