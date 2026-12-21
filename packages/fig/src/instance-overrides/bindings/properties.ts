import { cloneRecord } from '#fig/node-change/clone'

import type { GUID } from '@open-pencil/kiwi/fig'
import type { NodeChange } from '@open-pencil/kiwi/fig/codec'

import { sameGuid } from '../source-index'
import type {
  ComponentPropAssignment,
  ComponentPropDef,
  ComponentPropRef,
  ComponentPropValue
} from '../types'

/** Values belong to one component expansion, never a document-wide property map. */
export interface PropertyBinding {
  id: GUID
  value: ComponentPropValue
  origin: 'default' | 'assignment'
  /** Expansion depth of the owner that assigned the value; smaller is further out. */
  rank?: number
  /** The record that assigned the value. */
  ownerId?: string
  /** Values this binding replaced, innermost first; claims may still address them. */
  superseded?: ComponentPropValue[]
}

export function assignmentValue(
  assignment: ComponentPropAssignment
): ComponentPropValue | undefined {
  const value = assignment.value
  if (
    value &&
    (value.boolValue !== undefined ||
      value.textValue !== undefined ||
      value.guidValue !== undefined ||
      value.textDataValue !== undefined)
  )
    return value
  const variable = assignment.varValue?.value
  if (variable?.symbolIdValue?.guid) return { guidValue: variable.symbolIdValue.guid }
  if (variable?.boolValue !== undefined) return { boolValue: variable.boolValue }
  if (variable?.textValue !== undefined) return { textValue: variable.textValue }
  if (variable?.textDataValue !== undefined) return { textDataValue: variable.textDataValue }
  if (variable?.slotContentIdValue) return { slotContentIdValue: variable.slotContentIdValue }
  return undefined
}

export function instanceBindings(
  defaults: readonly PropertyBinding[],
  assignments: readonly ComponentPropAssignment[],
  rank?: number,
  ownerId?: string
): PropertyBinding[] {
  // Bindings are replaced, never changed in place, and applying one copies its value.
  const result = [...defaults]
  for (const assignment of assignments) {
    const value = assignmentValue(assignment)
    if (!assignment.defID || !value) continue
    const binding: PropertyBinding = {
      id: assignment.defID,
      value: cloneRecord(value),
      origin: 'assignment'
    }
    if (rank !== undefined) binding.rank = rank
    if (ownerId !== undefined) binding.ownerId = ownerId
    const index = result.findIndex((entry) => sameGuid(entry.id, binding.id))
    if (index === -1) {
      result.push(binding)
      continue
    }
    const previous = result[index]
    result[index] = {
      ...binding,
      superseded: [...(previous.superseded ?? []), cloneRecord(previous.value)]
    }
  }
  return result
}

const componentBindingDefaults = new WeakMap<object, PropertyBinding[]>()
const NO_COMPONENT_BINDINGS: PropertyBinding[] = []

export function componentBindings(source: NodeChange): PropertyBinding[] {
  const known = componentBindingDefaults.get(source)
  if (known) return known
  const definitions = source.componentPropDefs as ComponentPropDef[] | undefined
  if (!definitions?.length) {
    componentBindingDefaults.set(source, NO_COMPONENT_BINDINGS)
    return NO_COMPONENT_BINDINGS
  }
  const bindings: PropertyBinding[] = []
  for (const definition of definitions) {
    if (!definition.id || !definition.initialValue) continue
    bindings.push({
      id: definition.id,
      value: cloneRecord(definition.initialValue),
      origin: 'default'
    })
  }
  componentBindingDefaults.set(source, bindings)
  return bindings
}

export interface BoundPropertyClaim {
  definitionId: GUID
  field: 'visible' | 'textData' | 'symbolData' | 'slotContent'
  origin: PropertyBinding['origin']
}

// eslint-disable-next-line complexity -- binding fields across modes
export function bindSourceProperties(
  source: NodeChange,
  bindings: readonly PropertyBinding[],
  record?: (claim: BoundPropertyClaim, binding: PropertyBinding) => void
): NodeChange {
  const refs = source.componentPropRefs as
    | (ComponentPropRef & { isDeleted?: boolean })[]
    | undefined
  if (!refs?.length || bindings.length === 0) return source
  // Bindings replace whole fields, never write into one, so the record's values are shared and
  // a record no binding changes stays the same object.
  let result: NodeChange | undefined
  for (const ref of refs) {
    if (!ref.defID || ref.isDeleted) continue
    const binding = bindings.find((entry) => sameGuid(entry.id, ref.defID as GUID))
    if (!binding) continue
    const { value, origin } = binding
    const claim = (field: BoundPropertyClaim['field']): void => {
      record?.({ definitionId: { ...binding.id }, field, origin }, binding)
    }
    if (ref.componentPropNodeField === 'VISIBLE' && value.boolValue !== undefined) {
      result ??= { ...source }
      result.visible = value.boolValue
      claim('visible')
    } else if (ref.componentPropNodeField === 'TEXT_DATA') {
      const text =
        typeof value.textValue === 'string'
          ? value.textValue
          : (value.textValue?.characters ?? value.textDataValue?.characters)
      if (text !== undefined) {
        result ??= { ...source }
        if (text !== result.textData?.characters) result.derivedTextData = undefined
        result.textData = { ...result.textData, characters: text }
        claim('textData')
      }
    } else if (ref.componentPropNodeField === 'OVERRIDDEN_SYMBOL_ID' && value.guidValue) {
      result ??= { ...source }
      result.symbolData = { ...result.symbolData, symbolID: value.guidValue }
      claim('symbolData')
    } else if (ref.componentPropNodeField === 'SLOT_CONTENT_ID' && value.slotContentIdValue) {
      // The record keeps its fields; the expansion reads the content from the claim's binding.
      claim('slotContent')
    }
  }
  return result ?? source
}
