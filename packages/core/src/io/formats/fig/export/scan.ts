import { effectiveFigmaRawNodeFields } from '@open-pencil/fig'
import { parseGuidOrNull } from '@open-pencil/fig/node-change'
import { guidToString } from '@open-pencil/kiwi/fig/guid'
import type { ComponentPropertyDefinition, SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { readBehaviour } from '@open-pencil/scene-graph/behaviours'
import { hasMotion } from '@open-pencil/scene-graph/motion'
import type { GUID } from '@open-pencil/scene-graph/primitives'
import { ownsSlotContent } from '@open-pencil/scene-graph/slots'

export interface BehaviourCandidate {
  node: SceneNode
  behaviour: NonNullable<ReturnType<typeof readBehaviour>>
}

export interface ExportGraphScan {
  propertyIds: string[]
  savedCopyIds: string[]
  componentPropertyDefinitionsById: ReadonlyMap<string, ComponentPropertyDefinition>
  behaviours: BehaviourCandidate[]
  sourceGuids: Set<string>
  sourceOwners: Map<string, string>
  unsavedNodes: SceneNode[]
  hasSharedStyles: boolean
  hasSlotContent: boolean
  writesMotion: boolean
}

/** Whether a layer was opened from a file. A style keeps an ID of its own in `source.id`. */
function savedFromFile(node: SceneNode): boolean {
  if (!node.source.id) return false
  return node.sharedStyleType === null || parseGuidOrNull(node.source.id) !== null
}

/** What one export reads from the layers, gathered in one traversal of each kind. */
// eslint-disable-next-line complexity -- one pass collects every per-layer fact the write needs
export function scanExportGraph(graph: SceneGraph): ExportGraphScan {
  const propertyIds: string[] = []
  const seenProperties = new Set<string>()
  const savedCopyIds: string[] = []
  const componentPropertyDefinitionsById = new Map<string, ComponentPropertyDefinition>()
  const behaviours: BehaviourCandidate[] = []
  for (const node of graph.getAllNodes()) {
    for (const definition of node.componentPropertyDefinitions) {
      if (!seenProperties.has(definition.id)) {
        seenProperties.add(definition.id)
        propertyIds.push(definition.id)
      }
      if (!componentPropertyDefinitionsById.has(definition.id))
        componentPropertyDefinitionsById.set(definition.id, definition)
    }
    for (const reference of node.componentPropertyReferences)
      if (!seenProperties.has(reference.propertyId)) {
        seenProperties.add(reference.propertyId)
        propertyIds.push(reference.propertyId)
      }
    for (const propertyId of Object.keys(node.componentPropertyAssignments))
      if (!seenProperties.has(propertyId)) {
        seenProperties.add(propertyId)
        propertyIds.push(propertyId)
      }
    for (const spec of node.variantPropSpecs)
      if (!seenProperties.has(spec.propDefId)) {
        seenProperties.add(spec.propDefId)
        propertyIds.push(spec.propDefId)
      }
    if (node.type === 'COMPONENT' && node.parentId) {
      const parent = graph.getNode(node.parentId)
      if (parent?.type === 'COMPONENT_SET') {
        const saved = effectiveFigmaRawNodeFields(node).componentPropDefs
        for (const copy of Array.isArray(saved)
          ? (saved as Array<{ id?: GUID; parentPropDefId?: GUID }>)
          : [])
          if (copy.id && copy.parentPropDefId) savedCopyIds.push(guidToString(copy.id))
      }
    }
    const behaviour = readBehaviour(node)
    if (behaviour) behaviours.push({ node, behaviour })
  }

  const sourceGuids = new Set<string>()
  const sourceOwners = new Map<string, string>()
  const unsavedNodes: SceneNode[] = []
  let hasSharedStyles = false
  let hasSlotContent = false
  let writesMotion = false
  for (const node of graph.nodes.values()) {
    if (node.source.id) {
      sourceGuids.add(node.source.id)
      sourceOwners.set(node.source.id, node.id)
    }
    if (!savedFromFile(node) && node.id !== graph.rootId) unsavedNodes.push(node)
    if (!hasSharedStyles && node.sharedStyleType !== null) hasSharedStyles = true
    if (!writesMotion && hasMotion(node)) writesMotion = true
    if (!hasSlotContent && ownsSlotContent(graph, node)) hasSlotContent = true
  }

  return {
    propertyIds,
    savedCopyIds,
    componentPropertyDefinitionsById,
    behaviours,
    sourceGuids,
    sourceOwners,
    unsavedNodes,
    hasSharedStyles,
    hasSlotContent,
    writesMotion
  }
}
