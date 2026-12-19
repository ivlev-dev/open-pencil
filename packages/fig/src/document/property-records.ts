import { cloneRecord } from '#fig/node-change/clone'

import type { NodeChange } from '@open-pencil/kiwi/fig/codec'

import type { ComponentPropAssignment, ComponentPropRef } from '../instance-overrides/types'

interface PropertyDefinition {
  initialValue?: ComponentPropAssignment['value']
  varValue?: ComponentPropAssignment['varValue']
}

const BOUND_FIELDS = new Set(['VISIBLE', 'TEXT_DATA', 'OVERRIDDEN_SYMBOL_ID', 'SLOT_CONTENT_ID'])

/** Adapt current typed property values to the interpreter's common representation. */
function normalizeDefaults(node: NodeChange): void {
  const definitions = node.componentPropDefs as PropertyDefinition[] | undefined
  if (!definitions?.length) return
  for (const definition of definitions) {
    const value = definition.varValue?.value
    if (definition.initialValue || !value) continue
    definition.initialValue = value.symbolIdValue?.guid
      ? { guidValue: cloneRecord(value.symbolIdValue.guid) }
      : cloneRecord(value)
  }
}

/**
 * Figma binds a layer to component properties through its parameter map alone: a legacy
 * `componentPropRefs` entry draws nothing, whether or not the map repeats it (live-verified), so
 * the references are the map's.
 */
export function normalizeComponentPropertyRecords(node: NodeChange): void {
  normalizeDefaults(node)
  const entries = node.parameterConsumptionMap?.entries
  if (!entries?.length) {
    if (node.componentPropRefs !== undefined) Reflect.deleteProperty(node, 'componentPropRefs')
    return
  }
  const refs: ComponentPropRef[] = []
  for (const entry of entries) {
    const id = entry.variableData?.value?.propRefValue?.defId
    if (entry.variableData?.dataType !== 'PROP_REF' || !id || !entry.variableField) continue
    if (!BOUND_FIELDS.has(entry.variableField)) continue
    refs.push({ defID: cloneRecord(id), componentPropNodeField: entry.variableField })
  }
  if (refs.length) node.componentPropRefs = refs
  else if (node.componentPropRefs !== undefined) Reflect.deleteProperty(node, 'componentPropRefs')
}
