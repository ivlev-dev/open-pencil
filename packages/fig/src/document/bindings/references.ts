import { guidString } from '#fig/document/guid'
import { symbolOverridesOf, type SymbolOverride } from '#fig/instance-overrides/types'
import { motionVariableAliases } from '#fig/node-change/slides/motion'
import { variableConsumptionEntries } from '#fig/node-change/variable/bindings'
import { effectVariableAliases } from '#fig/node-change/variable/effects'
import { visitVariableReferences } from '#fig/node-change/variable/expression'

import type { GUID } from '@open-pencil/kiwi/fig'
import type { NodeChange } from '@open-pencil/kiwi/fig/codec'
import { stringToGuid } from '@open-pencil/kiwi/fig/guid'

import { normalizeComponentPropertyRecords } from '../property-records'
import { createResourceResolver } from '../resource-reference'
import { STYLE_REFERENCE_FIELDS, vectorStyleTable } from '../style-dependencies'

export interface BindingReferenceDiagnostic {
  sourceId: string
  field: string
  key: string
  path: readonly GUID[]
}

const NO_GUID_PATH: readonly GUID[] = []

function visitChildren(
  node: NodeChange,
  path: readonly GUID[],
  reportPath: boolean,
  visit: (node: NodeChange, path: readonly GUID[]) => void
): void {
  const overrides = symbolOverridesOf(node)
  for (const override of overrides) {
    visit(override, reportPath ? [...path, ...(override.guidPath?.guids ?? [])] : path)
  }
  const derived = node.derivedSymbolData as SymbolOverride[] | undefined
  if (derived?.length) {
    for (const override of derived) {
      visit(override, reportPath ? [...path, ...(override.guidPath?.guids ?? [])] : path)
    }
  }
}

type Report = (diagnostic: BindingReferenceDiagnostic) => void

/** Resolves a record's binding references in place, reporting the ones that name nothing. */
function createRecordNormalizer(resolve: ReturnType<typeof createResourceResolver>) {
  return (record: NodeChange, sourceId: string, report?: Report): void => {
    const normalize = (
      reference: NodeChange['variableSetID'],
      field: string,
      path: readonly GUID[]
    ): void => {
      if (!reference?.assetRef || reference.guid) return
      const id = resolve(reference)
      if (!id) {
        if (report)
          report({ sourceId, field, key: reference.assetRef.key, path: structuredClone(path) })
        return
      }
      reference.guid = stringToGuid(id)
    }
    // eslint-disable-next-line complexity -- one record's binding references, its ranges and overrides
    const visit = (node: NodeChange, path: readonly GUID[]): void => {
      normalizeComponentPropertyRecords(node)
      for (const entry of variableConsumptionEntries(node)) {
        visitVariableReferences(entry.variableData, (reference) =>
          normalize(reference, entry.variableField ?? 'unknown', path)
        )
      }
      const fills = node.fillPaints
      if (fills?.length)
        for (const paint of fills) {
          const alias = paint.colorVar?.value?.alias
          if (alias) normalize(alias, 'fillPaints', path)
        }
      const strokes = node.strokePaints
      if (strokes?.length)
        for (const paint of strokes) {
          const alias = paint.colorVar?.value?.alias
          if (alias) normalize(alias, 'strokePaints', path)
        }
      const effects = node.effects
      if (effects?.length)
        for (const effect of effects)
          for (const alias of effectVariableAliases(effect)) normalize(alias, 'effects', path)
      const interactions: unknown = node.prototypeInteractions
      const animations: unknown = node.objectAnimations
      if (
        (Array.isArray(interactions) && interactions.length > 0) ||
        (Array.isArray(animations) && animations.length > 0)
      )
        for (const alias of motionVariableAliases(node))
          normalize(alias, 'prototypeInteractions', path)
      const modeMap = node.variableModeBySetMap as
        | {
            entries?: Array<{ variableSetID?: NodeChange['variableSetID']; variableModeID?: GUID }>
          }
        | undefined
      if (modeMap?.entries?.length)
        for (const entry of modeMap.entries)
          normalize(entry.variableSetID, 'variableModeBySetMap', path)
      for (const field of STYLE_REFERENCE_FIELDS) {
        const reference = node[field]
        if (reference) normalize(reference, field, path)
      }
      // A text's ranges and a vector's regions bind variables and use styles in their own style
      // overrides.
      if (node.textData?.styleOverrideTable?.length)
        for (const override of node.textData.styleOverrideTable) visit(override, path)
      for (const override of vectorStyleTable(node)) visit(override, path)
      visitChildren(node, path, report !== undefined, visit)
    }
    visit(record, report ? [] : NO_GUID_PATH)
  }
}

/**
 * Resolves the binding references of one whole record in place, as the document pass resolves
 * every record: against the given records' variables, reporting what names nothing when asked.
 */
export function createBindingNormalizer(resources: readonly NodeChange[]) {
  const normalizeRecord = createRecordNormalizer(createResourceResolver(resources))
  return (record: NodeChange, report?: Report): void =>
    normalizeRecord(record, record.guid ? guidString(record.guid) : 'unknown', report)
}

/** Normalize supported binding references without mutating archive records or effective values. */
export function resolveDocumentBindingReferences(
  changes: readonly NodeChange[],
  report: Report
): NodeChange[] {
  const normalize = createBindingNormalizer(changes)
  return changes.map((source) => {
    const node = structuredClone(source)
    normalize(node, report)
    return node
  })
}
