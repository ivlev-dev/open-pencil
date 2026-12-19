import { guidString } from '#fig/document/guid'
import { vectorStyleTable } from '#fig/document/style-dependencies'
import {
  assignedSlotContent,
  forEachOverrideRecord,
  symbolDataOf,
  type ComponentPropAssignment
} from '#fig/instance-overrides/types'

import type { GUID } from '@open-pencil/kiwi/fig'
import type { NodeChange, Paint } from '@open-pencil/kiwi/fig/codec'

const NO_DEPENDENCIES: ReadonlySet<string> = new Set()

interface DependencyDefinition {
  type?: string
  initialValue?: ComponentPropAssignment['value']
  varValue?: ComponentPropAssignment['varValue']
  preferredValues?: { instanceSwapValues?: Array<{ key?: string; version?: string }> }
}

/** Source dependencies, including inactive defaults needed for later edits. No value/name guessing. */
export function componentDependencies(
  node: NodeChange,
  resolveReference?: (reference: NodeChange['variableSetID']) => string | undefined,
  reportExternalPreferred?: (key: string) => void
): ReadonlySet<string> {
  if (
    !node.symbolData?.symbolID &&
    !symbolDataOf(node)?.symbolOverrides?.length &&
    !(node.componentPropDefs as unknown[] | undefined)?.length &&
    !(node.componentPropAssignments as unknown[] | undefined)?.length
  )
    return NO_DEPENDENCIES
  const dependencies = new Set<string>()
  const add = (guid: GUID | undefined): void => {
    if (guid) dependencies.add(guidString(guid))
  }
  const assignment = (value: ComponentPropAssignment): void => {
    add(value.value?.guidValue)
    add(value.varValue?.value?.symbolIdValue?.guid)
  }
  forEachOverrideRecord(node, (source, override) => {
    add(symbolDataOf(source)?.symbolID)
    add(override?.overriddenSymbolID)
    for (const definition of (source.componentPropDefs as DependencyDefinition[] | undefined) ??
      []) {
      if (definition.type === 'INSTANCE_SWAP')
        assignment({ value: definition.initialValue, varValue: definition.varValue })
      if (definition.type === 'INSTANCE_SWAP' || definition.type === 'SLOT') {
        for (const preferred of definition.preferredValues?.instanceSwapValues ?? []) {
          if (!preferred.key) continue
          const id = resolveReference?.({
            assetRef: { key: preferred.key, version: preferred.version }
          })
          if (!id) {
            if (!reportExternalPreferred)
              throw new Error(`Unresolved preferred component ${preferred.key}`)
            reportExternalPreferred(preferred.key)
            continue
          }
          dependencies.add(id)
        }
      }
    }
    for (const value of (source.componentPropAssignments as
      | ComponentPropAssignment[]
      | undefined) ?? [])
      assignment(value)
  })
  return dependencies
}

/** Content frames that instance slot assignments name; they live on the internal canvas. */
export function slotContentDependencies(node: NodeChange): ReadonlySet<string> {
  if (
    !symbolDataOf(node)?.symbolOverrides?.length &&
    !(node.componentPropAssignments as unknown[] | undefined)?.length
  )
    return NO_DEPENDENCIES
  const dependencies = new Set<string>()
  forEachOverrideRecord(node, (source) => {
    for (const value of (source.componentPropAssignments as
      | ComponentPropAssignment[]
      | undefined) ?? []) {
      const content = assignedSlotContent(value.varValue?.value)
      if (content) dependencies.add(guidString(content))
    }
  })
  return dependencies
}

export function patternSourceDependencies(node: NodeChange): ReadonlySet<string> {
  let dependencies: Set<string> | undefined
  const add = (source: readonly Paint[] | undefined): void => {
    for (const paint of source ?? [])
      if (paint.type === 'PATTERN' && paint.sourceNodeId)
        (dependencies ??= new Set()).add(guidString(paint.sourceNodeId))
  }
  forEachOverrideRecord(node, (source) => {
    add(source.fillPaints)
    add(source.strokePaints)
    add(source.textDecorationFillPaints)
    for (const region of vectorStyleTable(source)) add(region.fillPaints)
    for (const range of source.textData?.styleOverrideTable ?? []) {
      add(range.fillPaints)
      add(range.textDecorationFillPaints)
    }
  })
  return dependencies ?? NO_DEPENDENCIES
}
