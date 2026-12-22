import { guidString } from '#fig/document/guid'
import { shareVariableConsumptionMaps } from '#fig/node-change/variable/bindings'

import type { NodeChange } from '@open-pencil/kiwi/fig/codec'

import type { BoundPropertyClaim } from '../bindings/properties'
import { UNINHERITED_COMPONENT_FIELDS } from '../fields'
import { readOverrideKey, type InterpreterIndex } from '../source-index'
import { assignedSlotContent, symbolDataOf, type ComponentPropAssignment } from '../types'
import type { RootResolution } from './root'
import type { InstanceOccurrence } from './types'

type Sources = InterpreterIndex['sources']

/** The name an instance of this occurrence takes by default: its variant set's, for a variant. */
function defaultInstanceName(sources: Sources, occurrence: InstanceOccurrence): string | undefined {
  const source = sources.get(occurrence.sourceId)
  if (source?.type === 'INSTANCE') return occurrence.properties.name
  const parentGuid = source?.parentIndex?.guid
  const parent = parentGuid ? sources.get(guidString(parentGuid)) : undefined
  return parent?.isStateGroup === true ? parent.name : occurrence.properties.name
}

/** What an occurrence expanded into: its component's root, or its own children. */
export interface Subtree {
  base: InstanceOccurrence | null
  children: InstanceOccurrence[]
  /** The component is gone; only the record itself remains addressable. */
  dangling?: true
}

function namesMissingSlotContent(sources: Sources, assignment: ComponentPropAssignment): boolean {
  const content = assignedSlotContent(assignment.varValue?.value)
  return !!content && !sources.has(guidString(content))
}

/** Whether an occurrence inherits its own name from an instance base. */
function baseHasOwnName(sources: Sources, base: InstanceOccurrence | null): boolean {
  return base !== null && base.hasOwnName && sources.get(base.sourceId)?.type === 'INSTANCE'
}

/** A swapped instance without a name of its own takes the replacement's default name. */
function applySwappedName(
  sources: Sources,
  occurrence: InstanceOccurrence,
  base: InstanceOccurrence | null,
  replaced: RootResolution['replaced']
): void {
  if (base && replaced.length && !occurrence.hasOwnName)
    occurrence.properties.name = defaultInstanceName(sources, base) ?? base.properties.name
}

/** The component assignments of an instance occurrence, and those its owners assigned. */
const NO_ASSIGNMENTS: ComponentPropAssignment[] = []

function assignInstanceProperties(
  sources: Sources,
  occurrence: InstanceOccurrence,
  groups: RootResolution['groups']
): void {
  let assignments: ComponentPropAssignment[] | undefined
  let owned: string[] | undefined
  let ownerGroup = false
  for (const group of groups) {
    for (const assignment of group.assignments) {
      // A slot whose content frame is gone falls back to its component's content.
      if (namesMissingSlotContent(sources, assignment)) continue
      ;(assignments ??= []).push(assignment)
      if (ownerGroup && assignment.defID) (owned ??= []).push(guidString(assignment.defID))
    }
    ownerGroup = true
  }
  occurrence.properties.componentPropAssignments = assignments ?? NO_ASSIGNMENTS
  occurrence.ownerAssignedProperties = owned
}

export function markEffectsWrittenByInstance(occurrence: InstanceOccurrence): void {
  occurrence.scaleSavedInOwnEffectBindings = symbolDataOf(occurrence.properties)?.uniformScaleFactor
}

const UNINHERITED: Record<string, true | undefined> = Object.create(null) as Record<
  string,
  true | undefined
>
for (const field of UNINHERITED_COMPONENT_FIELDS) UNINHERITED[field] = true
const EMPTY_PROPERTIES: Record<string, unknown> = {}

/** A shallow copy of a record without the fields an instance inherits nothing of. */
function copyWithoutFields(record: NodeChange): NodeChange {
  const properties: Record<string, unknown> = {}
  for (const key in record) {
    if (UNINHERITED[key]) continue
    properties[key] = record[key]
  }
  return properties
}

/** The occurrence a record places: its own fields over the subtree it expanded. */
// eslint-disable-next-line complexity -- one occurrence's identity, properties, and claims are built together
export function createOccurrence(
  sources: Sources,
  id: string,
  raw: NodeChange,
  source: NodeChange,
  { effective, replaced, groups }: RootResolution,
  { base, children: expanded }: Subtree,
  bindingClaims: BoundPropertyClaim[]
): InstanceOccurrence {
  const original = raw.symbolData?.symbolID
  const sourceComponentOverrideKey = original
    ? readOverrideKey(sources.get(guidString(original))?.overrideKey)
    : undefined
  const properties: NodeChange = base ? copyWithoutFields(base.properties) : { ...source }
  if (base) Object.assign(properties, source)
  if (effective && source.symbolData)
    properties.symbolData = { ...source.symbolData, symbolID: effective }
  const baseProperties = base?.properties
  if (
    baseProperties?.variableConsumptionMap ||
    baseProperties?.parameterConsumptionMap ||
    source.variableConsumptionMap ||
    source.parameterConsumptionMap
  )
    Object.assign(
      properties,
      shareVariableConsumptionMaps(baseProperties ?? EMPTY_PROPERTIES, source)
    )
  let variableBindingScales: Record<string, number> | undefined
  if (base?.variableBindingScales) {
    for (const field in base.variableBindingScales)
      if (Object.hasOwn(base.variableBindingScales, field)) {
        variableBindingScales = { ...base.variableBindingScales }
        break
      }
  }
  const occurrence: InstanceOccurrence = {
    sourceId: id,
    sourceComponentId: original,
    sourceComponentOverrideKey,
    mainComponentId: base ? (base.mainComponentId ?? base.sourceId) : null,
    mainComponentOverrideKey: base
      ? (base.mainComponentOverrideKey ?? base.overrideKey)
      : undefined,
    hasOwnName: baseHasOwnName(sources, base),
    propertyClaims: base ? [...base.propertyClaims] : [],
    variableBindingScales,
    bindingClaims,
    overrideKey: readOverrideKey(source.overrideKey),
    // The record is the top layer of its own root: its fields are placed state.
    properties,
    children: expanded
  }
  if (source.effects) {
    markEffectsWrittenByInstance(occurrence)
  }
  if (source.type === 'INSTANCE') {
    assignInstanceProperties(sources, occurrence, groups)
  }
  applySwappedName(sources, occurrence, base, replaced)
  return occurrence
}
