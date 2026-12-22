import { ref } from 'vue'

import { updateAISetupState } from '@/app/settings/preferences/store'

/** `welcome` introduces OpenPencil first; `guided` starts at the setup questions. */
export type AISetupEntry = 'welcome' | 'guided'

export const aiSetupDialogOpen = ref(false)
export const aiSetupEntry = ref<AISetupEntry>('guided')
/** The welcome points to the tour, except when it is offered over the tour itself. */
export const aiSetupOffersTour = ref(true)

export function openAISetup(entry: AISetupEntry = 'guided', offersTour = true): void {
  aiSetupEntry.value = entry
  aiSetupOffersTour.value = offersTour
  aiSetupDialogOpen.value = true
}

/** Closing guided setup in any way counts as done, so the welcome is offered only once. */
export function closeAISetup(): void {
  aiSetupDialogOpen.value = false
  updateAISetupState('done')
}

/**
 * Offers the welcome to a fresh install; anyone who already configured AI never sees it.
 * Loads the model settings only when a first-run check is made.
 */
export async function offerAISetupOnFirstRun({ inTour }: { inTour: boolean }): Promise<boolean> {
  const { offerFirstRunAISetup } = await import('./first-run')
  return offerFirstRunAISetup({ inTour })
}
