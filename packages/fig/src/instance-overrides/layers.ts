import { guidString } from '#fig/document/guid'

import type { GUID } from '@open-pencil/kiwi/fig'
import type { NodeChange } from '@open-pencil/kiwi/fig/codec'

import type { InstanceAssignmentDiagnostic } from './occurrence/types'
import { symbolOverridesOf, type ComponentPropAssignment } from './types'

/** Mutable per-owner frame shared by the layers an owner declares. */
export interface Owner {
  readonly id: string
  /** Expansion depth of the owner; smaller is further out and applies later. */
  readonly rank: number
  mainComponentId: string | null
  /** Assignment layers whose target did not exist, reported once the owner is built. */
  readonly unresolved: InstanceAssignmentDiagnostic[]
}

/** The last instance boundary a layer crossed whose component was replaced. */
export interface ReplacedBoundary {
  readonly replaced: readonly GUID[]
  /** The layer's path relative to that boundary. */
  readonly path: readonly GUID[]
}

/** A swap or assignment addressed relative to the expansion that receives it. */
export interface StructuralLayer {
  readonly owner: Owner
  /** Complete path as declared, for diagnostics. */
  readonly declaredPath: readonly GUID[]
  readonly path: readonly GUID[]
  readonly swap?: GUID
  readonly assignments: readonly ComponentPropAssignment[]
  /** Set when an outer decision replaced a component this layer was written against. */
  readonly boundary?: ReplacedBoundary
}

export interface PropertyLayer {
  readonly path: readonly GUID[]
  readonly props: Record<string, unknown>
}

export interface AssignmentGroup {
  readonly assignments: readonly ComponentPropAssignment[]
  readonly rank: number
  /** The record that declared the assignments. */
  readonly ownerId?: string
}

/**
 * The properties outer owners assign an instance, which `keeps` filters as the instance's own
 * assignment list is filtered, so a dropped assignment is not recorded as an owner's either.
 */
export function ownerAssignedProperties(
  groups: readonly AssignmentGroup[],
  keeps: (assignment: ComponentPropAssignment) => boolean
): string[] {
  return groups
    .slice(1)
    .flatMap((group) => group.assignments)
    .filter(keeps)
    .flatMap((assignment) => (assignment.defID ? [guidString(assignment.defID)] : []))
}

const NO_PROPERTY_LAYERS: PropertyLayer[] = []

export function ownModeClaims(placed: NodeChange): PropertyLayer[] {
  const component = placed.symbolData?.symbolID
  if (placed.type !== 'INSTANCE' || !component || !placed.variableModeBySetMap) {
    return NO_PROPERTY_LAYERS
  }
  return [{ path: [component], props: { variableModeBySetMap: placed.variableModeBySetMap } }]
}

/** Split an owner's saved overrides into structural layers and property claims. */
const NO_STRUCTURAL_LAYERS: StructuralLayer[] = []
const NO_OWN_LAYERS = {
  structural: NO_STRUCTURAL_LAYERS,
  claims: NO_PROPERTY_LAYERS
}

export function ownLayers(
  source: NodeChange,
  owner: Owner
): { structural: StructuralLayer[]; claims: PropertyLayer[] } {
  const overrides = symbolOverridesOf(source)
  if (overrides.length === 0) return NO_OWN_LAYERS
  const structural: StructuralLayer[] = []
  const claims: PropertyLayer[] = []
  for (const override of overrides) {
    const path = override.guidPath?.guids ?? []
    if (!path.length) continue
    const swap = override.overriddenSymbolID
    const assignments = override.componentPropAssignments ?? []
    if (swap || assignments.length)
      structural.push({ owner, declaredPath: path, path, swap, assignments })
    let props: Record<string, unknown> | undefined
    for (const key in override) {
      if (
        !Object.hasOwn(override, key) ||
        key === 'guidPath' ||
        key === 'overriddenSymbolID' ||
        key === 'componentPropAssignments'
      )
        continue
      ;(props ??= {})[key] = override[key]
    }
    if (props) claims.push({ path, props })
  }
  return { structural, claims }
}
