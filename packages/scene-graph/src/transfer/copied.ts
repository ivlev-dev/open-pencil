import { isEqual, mapValues } from 'es-toolkit'

import { componentPropertyDefinitions } from '../components/properties'
import type { SceneGraph } from '../graph'
import { remapInstanceOverrideState } from '../instances/overrides'
import { remapStyleRunReferences } from '../text/references'
import type { ComponentPropertyDefinition, SceneNode } from '../types'

/** How a layer's references to other layers are resolved anew. */
export interface ReferenceResolvers {
  /** The component a reference names now; `previous` is the one the layer named, if any. */
  component: (id: string, previous: string | null) => string
  /** The layer an override names now; `component` is the one its instance now draws. */
  layer: (id: string, component: string | null) => string
  /** The layer a connector's end follows now. */
  endpoint: (id: string) => string
  /**
   * The layer a text link names now. Without it links keep naming their layers, as Figma's
   * duplicate and paste do (desktop 126); copies into another document, which lacks those
   * layers, pass it.
   */
  link?: (id: string) => string
  variable: (id: string) => string
}

/** Copies placed in another document, whose text links must follow the copy. */
export interface CopiedReferenceOptions {
  followTextLinks?: boolean
  /**
   * Layers the target already holds in place of ones left out of the copy, by the ID each stands
   * for. References to them point there; the layers themselves are not copies and stay as they are.
   */
  aliases?: ReadonlyMap<string, string>
}

function swapPropertyIds(definitions: readonly ComponentPropertyDefinition[]): string[] {
  const ids: string[] = []
  for (const definition of definitions) {
    if (definition.type === 'INSTANCE_SWAP') ids.push(definition.id)
  }
  return ids
}

/** The instance-swap properties `nodes` define, whose values name components. */
export function instanceSwapPropertyIds(nodes: Iterable<SceneNode>): Set<string> {
  const ids = new Set<string>()
  for (const node of nodes) {
    for (const definition of node.componentPropertyDefinitions) {
      if (definition.type === 'INSTANCE_SWAP') ids.add(definition.id)
    }
  }
  return ids
}

/**
 * `node`'s references to other layers, resolved anew: its main component, the layers its
 * overrides change and the components they swap in, the components its instance-swap properties
 * default to or are set to, and the layers its connector ends follow. `previous` is the layer
 * whose references these replace, so a resolver can keep what it already pointed at. Only the
 * fields whose references change are returned: every write is an update collaboration sends.
 */
// eslint-disable-next-line complexity -- resolves every reference kind a copied layer can hold
export function resolvedReferences(
  node: SceneNode,
  previous: SceneNode,
  resolve: ReferenceResolvers,
  swapProperties: ReadonlySet<string>
): Partial<SceneNode> {
  const changes: Partial<SceneNode> = {}
  const componentId = node.componentId
    ? resolve.component(node.componentId, previous.componentId)
    : null
  if (componentId !== node.componentId) changes.componentId = componentId
  if (node.instanceOverrides.self.size > 0 || node.instanceOverrides.descendants.size > 0) {
    const overrides = remapInstanceOverrideState(node.instanceOverrides, {
      node: (id) => resolve.layer(id, componentId),
      variable: resolve.variable
    })
    if (!isEqual(overrides, node.instanceOverrides)) changes.instanceOverrides = overrides
  }
  if (node.componentPropertyDefinitions.length > 0) {
    const previousDefaults = new Map(
      previous.componentPropertyDefinitions.map((definition) => [
        definition.id,
        definition.defaultValue
      ])
    )
    const definitions = node.componentPropertyDefinitions.map((definition) =>
      definition.type === 'INSTANCE_SWAP' && definition.defaultValue
        ? {
            ...definition,
            defaultValue: resolve.component(
              definition.defaultValue,
              previousDefaults.get(definition.id) ?? null
            )
          }
        : definition
    )
    if (!isEqual(definitions, node.componentPropertyDefinitions))
      changes.componentPropertyDefinitions = definitions
  }
  if (swapProperties.size > 0 && Object.keys(node.componentPropertyAssignments).length > 0) {
    const assignments = mapValues(node.componentPropertyAssignments, (value, id) =>
      swapProperties.has(id)
        ? resolve.component(value, previous.componentPropertyAssignments[id] ?? null)
        : value
    )
    if (!isEqual(assignments, node.componentPropertyAssignments))
      changes.componentPropertyAssignments = assignments
  }
  if (node.connectorStart || node.connectorEnd) {
    for (const field of ['connectorStart', 'connectorEnd'] as const) {
      const endpoint = node[field]
      const nodeId = endpoint?.nodeId ? resolve.endpoint(endpoint.nodeId) : null
      if (endpoint && nodeId && nodeId !== endpoint.nodeId) changes[field] = { ...endpoint, nodeId }
    }
  }
  if (resolve.link && node.styleRuns.length > 0) {
    const styleRuns = remapStyleRunReferences(node.styleRuns, {
      variable: (id) => id,
      style: (id) => id,
      node: resolve.link
    })
    if (!isEqual(styleRuns, node.styleRuns)) changes.styleRuns = styleRuns
  }
  return changes
}

/**
 * Points copied layers at one another, as `prepareNodeTransfer` does for a paste: an instance's
 * main component, the layers its overrides change and the components they swap in, the
 * components an instance-swap property defaults to or is set to, and the layers a connector's
 * ends follow. `mappedIds` maps each copied layer to its copy, such as a library copy or a design
 * JSX render folded into the layers it replaces; a reference outside the copy stays as it is, and
 * so do variable IDs, since the copies keep their source's variables. Text links follow the copy
 * only with `followTextLinks`, and `aliases` points references at layers already there.
 */
export function remapCopiedReferences(
  graph: SceneGraph,
  mappedIds: ReadonlyMap<string, string>,
  options: CopiedReferenceOptions = {}
): void {
  const mapped = (id: string) => mappedIds.get(id) ?? options.aliases?.get(id) ?? id
  const resolve: ReferenceResolvers = {
    component: mapped,
    layer: mapped,
    endpoint: mapped,
    link: options.followTextLinks ? mapped : undefined,
    variable: (id) => id
  }
  const copies = [...mappedIds.values()].flatMap((id) => graph.getNode(id) ?? [])
  const copiedSwaps = instanceSwapPropertyIds(copies)
  const noSwaps: ReadonlySet<string> = new Set()
  for (const node of copies) {
    // An instance's swap property may be defined on a component the copy leaves behind.
    const ownDefinitions = node.type === 'INSTANCE' ? componentPropertyDefinitions(graph, node) : []
    const ownSwaps = ownDefinitions.length > 0 ? swapPropertyIds(ownDefinitions) : []
    let swapProperties: ReadonlySet<string> = copiedSwaps
    if (ownSwaps.length > 0) {
      swapProperties =
        copiedSwaps.size > 0 ? new Set([...copiedSwaps, ...ownSwaps]) : new Set(ownSwaps)
    } else if (swapProperties.size === 0) {
      swapProperties = noSwaps
    }
    const changes = resolvedReferences(node, node, resolve, swapProperties)
    let hasChanges = false
    for (const key in changes) {
      if (Object.hasOwn(changes, key)) {
        hasChanges = true
        break
      }
    }
    if (hasChanges) graph.updateNode(node.id, changes)
  }
}
