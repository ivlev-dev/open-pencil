import { ref } from 'vue'

/** Whether File → Open from URL… is showing its dialog. */
export const openURLDialogOpen = ref(false)

export function showOpenURLDialog(): void {
  openURLDialogOpen.value = true
}
