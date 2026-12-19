import type { GUID } from '@open-pencil/kiwi/fig'
import { guidToString } from '@open-pencil/kiwi/fig/guid'

/** A GUID's `session:local` name, remembered per decoded GUID object it is read from. */
const names = new WeakMap<GUID, string>()

/** `guidToString`, reusing the name of a GUID that records and indexes share. */
export function guidString(guid: GUID): string {
  let name = names.get(guid)
  if (name === undefined) {
    name = guidToString(guid)
    names.set(guid, name)
  }
  return name
}
