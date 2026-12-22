import type { GUID } from '@open-pencil/kiwi/fig'

/** A GUID's name, remembered per decoded GUID object it is read from. */
const names = new WeakMap<GUID, string>()

/**
 * Names already made, by session and local id, so copies of one GUID decoded into different
 * objects share one string: bindings, overrides and component references repeat a few ids across
 * thousands of layers. Bounded so a session that reads many one-off records does not keep every
 * name it ever made.
 */
const internedBySession = new Map<number, Map<number, string>>()
const MAX_INTERNED_NAMES = 250_000
let internedCount = 0

/** `guidToString`, reusing the name of a GUID that records, indexes, and layers share. */
export function guidString(guid: GUID): string {
  let name = names.get(guid)
  if (name !== undefined) return name
  let byLocal = internedBySession.get(guid.sessionID)
  if (byLocal) {
    name = byLocal.get(guid.localID)
    if (name !== undefined) {
      names.set(guid, name)
      return name
    }
  }
  name = `${guid.sessionID}:${guid.localID}`
  if (internedCount >= MAX_INTERNED_NAMES) {
    internedBySession.clear()
    internedCount = 0
    byLocal = undefined
  }
  if (!byLocal) {
    byLocal = new Map()
    internedBySession.set(guid.sessionID, byLocal)
  }
  byLocal.set(guid.localID, name)
  internedCount++
  names.set(guid, name)
  return name
}
