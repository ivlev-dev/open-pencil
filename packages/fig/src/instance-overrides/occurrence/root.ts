import { guidString } from '#fig/document/guid'

import type { GUID } from '@open-pencil/kiwi/fig'
import type { NodeChange } from '@open-pencil/kiwi/fig/codec'

import type { AssignmentGroup, Owner, StructuralLayer } from '../layers'
import { idOf, readOverrideKey, sameGuid, type InterpreterIndex } from '../source-index'
import type { ComponentPropAssignment } from '../types'

type Sources = InterpreterIndex['sources']

/** A component and its override key both address the root of an instance's expansion. */
export const NO_GUIDS: GUID[] = []

export function componentKeys(sources: Sources, guid: GUID | undefined): GUID[] {
  if (!guid) return NO_GUIDS
  const key = readOverrideKey(sources.get(guidString(guid))?.overrideKey)
  return key ? [guid, key] : [guid]
}

export interface RootResolution {
  effective: GUID | undefined
  /** Components superseded on the way to `effective`, innermost decision first. */
  replaced: GUID[]
  /** The owner whose swap chose `effective`, when a swap chose it. */
  swappedBy: Owner | undefined
  groups: AssignmentGroup[]
  descendant: StructuralLayer[]
}

/** Components an occurrence would have expanded before outer bindings replaced them. */
function bindingHistory(
  raw: NodeChange,
  effective: GUID | undefined,
  superseded: readonly GUID[]
): GUID[] {
  const original = raw.symbolData?.symbolID
  if (!effective) return []
  return [...(original ? [original] : []), ...superseded].filter(
    (component) => !sameGuid(component, effective)
  )
}

/**
 * Root layers select the effective component and the complete assignment list, in
 * inner-to-outer order so later entries win. Everything else addresses a descendant.
 */
const NO_ROOT_GROUPS: AssignmentGroup[] = []
const NO_ROOT_LAYERS: StructuralLayer[] = []
const NO_ROOT_RESOLUTION: RootResolution = {
  effective: undefined,
  replaced: NO_GUIDS,
  swappedBy: undefined,
  groups: NO_ROOT_GROUPS,
  descendant: NO_ROOT_LAYERS
}

export function resolveRoot(
  sources: Sources,
  raw: NodeChange,
  source: NodeChange,
  superseded: readonly GUID[],
  structural: readonly StructuralLayer[],
  rank: number
): RootResolution {
  // An ordinary layer has no component identity, assignments, or structural layers to resolve.
  if (
    structural.length === 0 &&
    source.type !== 'INSTANCE' &&
    source.type !== 'SYMBOL' &&
    !raw.symbolData?.symbolID &&
    !source.symbolData?.symbolID &&
    !(source.componentPropAssignments as unknown[] | undefined)?.length
  ) {
    return NO_ROOT_RESOLUTION
  }
  let effective = source.symbolData?.symbolID
  const replaced = bindingHistory(raw, effective, superseded)
  const keys = [
    ...componentKeys(sources, raw.symbolData?.symbolID),
    ...componentKeys(sources, effective)
  ]
  const isKey = (guid: GUID): boolean => keys.some((key) => sameGuid(key, guid))
  const groups: AssignmentGroup[] = [
    {
      assignments: (source.componentPropAssignments ?? []) as ComponentPropAssignment[],
      rank,
      ownerId: idOf(raw)
    }
  ]
  const descendant: StructuralLayer[] = []
  let swappedBy: Owner | undefined
  const swapRoot = (swap: GUID, owner: Owner): void => {
    if (!effective) throw new Error('Swap target is not an instance')
    if (!sameGuid(effective, swap)) replaced.push(effective)
    effective = swap
    swappedBy = owner
    // Later layers may address the root through the replacement's identity.
    for (const key of componentKeys(sources, effective)) if (!isKey(key)) keys.push(key)
  }
  for (const layer of structural) {
    const addressesRoot = layer.path.length === 0 || isKey(layer.path[0])
    if (!addressesRoot || layer.path.length > 1) {
      descendant.push(addressesRoot ? { ...layer, path: layer.path.slice(1) } : layer)
      continue
    }
    if (layer.swap) swapRoot(layer.swap, layer.owner)
    if (layer.assignments.length)
      groups.push({
        assignments: layer.assignments,
        rank: layer.owner.rank,
        ownerId: layer.owner.id
      })
  }
  return { effective, replaced, swappedBy, groups, descendant }
}
