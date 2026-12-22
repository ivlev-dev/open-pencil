import { aiModelSettings } from '@/app/ai/models/store'
import { pairedWithAgent } from '@/app/cloud/integration'
import { appPreferences, updateAISetupState } from '@/app/settings/preferences/store'

import { isUnconfiguredModelSettings } from './apply'
import { openAISetup } from './dialog'

/**
 * Offers the welcome to a fresh install; anyone who already configured AI never sees it.
 * Returns whether the welcome opened.
 */
export function offerFirstRunAISetup({ inTour }: { inTour: boolean }): boolean {
  // The native test binary starts every run with an empty data store.
  if (import.meta.env.MODE === 'native-test') return false
  if (appPreferences.value.onboarding.aiSetup === 'done') return false
  // Someone who came through their agent is here to watch it design; the welcome waits for a visit
  // without one.
  if (pairedWithAgent()) return false
  if (!isUnconfiguredModelSettings(aiModelSettings.value)) {
    updateAISetupState('done')
    return false
  }
  openAISetup('welcome', !inTour)
  return true
}
