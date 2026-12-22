import type { StorageDocumentBinding } from '@/app/integrations/storage/types'

import { CLOUD_STORAGE_PROVIDER_ID } from './constants'

/** Whether a document is kept in an OpenPencil Cloud workspace. */
export function isCloudBinding(binding: StorageDocumentBinding | null): boolean {
  return binding?.providerId === CLOUD_STORAGE_PROVIDER_ID
}
