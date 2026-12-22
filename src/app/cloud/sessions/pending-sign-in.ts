import { useSessionStorage } from '@vueuse/core'
import { ref } from 'vue'

import { IS_BROWSER } from '@/constants'

/** The server this tab left to sign in to; per tab, so another tab's return is not taken. */
export const pendingCloudSignIn = IS_BROWSER
  ? useSessionStorage<string | null>('open-pencil:cloud-sign-in', null)
  : ref<string | null>(null)

/** Whether this tab left, or is leaving, to sign in, and has yet to pick the server up again. */
export function leftForCloudSignIn(): boolean {
  return pendingCloudSignIn.value !== null
}

/** The server this tab left to sign in to, once, after coming back. */
export function takePendingCloudSignIn(): string | null {
  const serverId = pendingCloudSignIn.value
  pendingCloudSignIn.value = null
  return serverId
}
