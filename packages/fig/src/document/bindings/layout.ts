import {
  resolvedNumericBindingUpdate,
  numericVariableBindingScales
} from '#fig/node-change/variable/bindings'
import { effectBindingScales } from '#fig/node-change/variable/effects'
import { isEmptyObject } from 'es-toolkit/predicate'

import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { fitPlacedBooleans } from '@open-pencil/scene-graph/group-bounds'
import { forEachInstanceOverride } from '@open-pencil/scene-graph/instances/overrides'
import { isSharedEmpty } from '@open-pencil/scene-graph/node-defaults'
import {
  collectResizeDescendants,
  computeConstrainedResizeChanges,
  type KeptSizes
} from '@open-pencil/scene-graph/resize'
import { instanceScaleLevels } from '@open-pencil/scene-graph/scaling'
import {
  boundNumberAtScale,
  createNodeVariableResolver,
  isNumericVariableBindingField,
  isSizeField,
  sizeFollowingLockedRatio,
  type NodeBindingResolver,
  type SizeField
} from '@open-pencil/scene-graph/variables'

const SIZE_FIELD_NAMES: readonly SizeField[] = ['width', 'height']
const FLOAT32_SIZE_NOISE = 1e-3

function sameSize(before: number, after: number | undefined): boolean {
  return after === undefined || Math.abs(after - before) < FLOAT32_SIZE_NOISE
}

type BoundSizes = Map<string, Partial<Pick<SceneNode, 'width' | 'height'>>>
type SizeFieldsById = Map<string, Set<SizeField>>

function addSizeField(fields: SizeFieldsById, id: string, field: SizeField) {
  const forNode = fields.get(id) ?? new Set<SizeField>()
  forNode.add(field)
  fields.set(id, forNode)
}

interface SizeBindings {
  leftToConstraints: SizeFieldsById
}

export interface SavedBoxes {
  sizes: ReadonlySet<string>
  placements: ReadonlySet<string>
}

interface LayoutBinding {
  node: SceneNode
  field: string
  updates: Partial<SceneNode>
}

function depthOf(graph: SceneGraph, node: SceneNode): number {
  let depth = 0
  for (let parent = node.parentId; parent; parent = graph.getNode(parent)?.parentId ?? null) {
    depth++
  }
  return depth
}

/**
 * The sides each layer keeps through its parent's resize: all of a size Figma saved, and the sides
 * a binding sets at the size they had. Figma places a layer by its parent's constraints at its old
 * size, then its own binding resizes it from its top-left, the side a locked ratio follows included
 * (Figma desktop 126).
 */
function keptSizes(
  graph: SceneGraph,
  originals: ReadonlyMap<string, Pick<SceneNode, 'width' | 'height'>>,
  sizeBindings: SizeBindings,
  savedSizes: ReadonlySet<string>
): KeptSizes {
  const kept: BoundSizes = new Map()
  for (const [id, original] of originals) {
    const bound = graph.getNode(id)?.boundVariables ?? {}
    const leftToConstraints = sizeBindings.leftToConstraints.get(id)
    const keptFields = savedSizes.has(id)
      ? SIZE_FIELD_NAMES
      : SIZE_FIELD_NAMES.filter((field) => field in bound && !leftToConstraints?.has(field))
    const size = Object.fromEntries(keptFields.map((field) => [field, original[field]]))
    if (!isEmptyObject(size)) {
      kept.set(id, size)
    }
  }
  return kept
}

function resizeWithConstraints(
  graph: SceneGraph,
  node: SceneNode,
  updates: Partial<SceneNode>,
  saved: SavedBoxes,
  sizeBindings: SizeBindings
) {
  const before = { width: node.width, height: node.height }
  const unchanged = sameSize(before.width, updates.width) && sameSize(before.height, updates.height)
  if (unchanged) {
    graph.updateNode(node.id, updates)
    return
  }
  const originals = collectResizeDescendants(graph, node.id)
  graph.updateNode(node.id, updates)
  const after = graph.getNode(node.id)
  if (!originals || !after) {
    return
  }
  for (const id of originals.keys()) {
    if (saved.placements.has(id)) {
      originals.delete(id)
    }
  }
  const kept = keptSizes(graph, originals, sizeBindings, saved.sizes)
  const placed = computeConstrainedResizeChanges(graph, node.id, before, after, originals, kept)
  for (const [id, change] of placed) {
    graph.updateNode(id, change)
  }
  // The booleans placed take their results' boxes where a measurer is installed, as a resize does.
  fitPlacedBooleans(graph, originals)
}

function sizesOverriddenBy(materialized: readonly SceneNode[]): SizeFieldsById {
  // An instance and the descendants its overrides name materialize together, so the owners
  // that matter for these nodes are among them.
  const sizesOverridden: SizeFieldsById = new Map()
  for (const owner of materialized) {
    if (owner.type !== 'INSTANCE') continue
    forEachInstanceOverride(owner.instanceOverrides, (id, field) => {
      if (isSizeField(field)) {
        addSizeField(sizesOverridden, id || owner.id, field)
      }
    })
  }
  return sizesOverridden
}

/** The number a node's bound variable gives a field in the node's modes, at its binding's scale. */
function boundNumber(
  graph: SceneGraph,
  node: SceneNode,
  reader: NodeBindingResolver,
  field: string,
  scales: Readonly<Record<string, number | undefined>>,
  levels: ReturnType<typeof instanceScaleLevels>
): number | undefined {
  // Each collection an alias reaches resolves in the mode the node is in for it.
  const value = reader.number(node.boundVariables[field])
  if (value === undefined) return undefined
  return field === 'opacity'
    ? value
    : boundNumberAtScale(graph, node, field, value, scales[field], levels)
}

function hasOwnKeys(value: object): boolean {
  for (const key in value) if (Object.hasOwn(value, key)) return true
  return false
}

/** Two numeric binding-scale records agree, keys and values alike. */
function sameScales(
  left: Readonly<Record<string, number | undefined>>,
  right: Readonly<Record<string, number | undefined>>
): boolean {
  let count = 0
  for (const key in left) {
    if (!Object.hasOwn(left, key)) continue
    count++
    if (left[key] !== right[key]) return false
  }
  for (const key in right) {
    if (!Object.hasOwn(right, key)) continue
    count--
    if (count < 0) return false
  }
  return count === 0
}

/**
 * Updates a layer's binding scales for the layout it was placed in, when it binds any numeric
 * field or already declares scales; returns the scales when numeric bindings need resolving.
 */
function updateBindingScales(
  graph: SceneGraph,
  node: SceneNode,
  layoutScale: number
): Readonly<Record<string, number | undefined>> | null {
  // Most layers bind nothing and declare no scales, which share the empty record.
  if (isSharedEmpty(node.boundVariables) && isSharedEmpty(node.variableBindingScales)) return null
  let numeric = false
  for (const field in node.boundVariables) {
    if (!Object.hasOwn(node.boundVariables, field)) continue
    if (isNumericVariableBindingField(field)) {
      numeric = true
      break
    }
  }
  const hasScales = hasOwnKeys(node.variableBindingScales)
  if (!numeric && !hasScales && layoutScale === 1) return null
  const scales = {
    ...numericVariableBindingScales(node.boundVariables, layoutScale, node.variableBindingScales),
    ...effectBindingScales(node.variableBindingScales)
  }
  if ((hasScales || hasOwnKeys(scales)) && !sameScales(node.variableBindingScales, scales))
    graph.updateNode(node.id, { variableBindingScales: scales })
  return numeric ? scales : null
}

/** Apply resolved scalar layout values after hierarchy and explicit modes exist. */
export function applyDocumentLayoutBindings(
  graph: SceneGraph,
  saved: SavedBoxes,
  materialized: readonly SceneNode[],
  layoutScales: ReadonlyMap<string, number> = new Map()
): void {
  const sizesOverridden = sizesOverriddenBy(materialized)
  const bindings: LayoutBinding[] = []
  const sizeBindings: SizeBindings = { leftToConstraints: new Map() }
  for (const node of materialized) {
    const scales = updateBindingScales(graph, node, layoutScales.get(node.id) ?? 1)
    if (!scales) continue
    const sizes = sizesOverridden.get(node.id)
    const overridden = (field: SizeField) => sizes?.has(field) ?? false
    const reader = createNodeVariableResolver(graph, node.id)
    const levels = instanceScaleLevels(graph, node)
    for (const field in node.boundVariables) {
      if (!Object.hasOwn(node.boundVariables, field)) continue
      if (!isNumericVariableBindingField(field)) continue
      if (isSizeField(field) && saved.sizes.has(node.id)) continue
      if (isSizeField(field) && overridden(field)) continue
      const effectiveValue = boundNumber(graph, node, reader, field, scales, levels)
      if (effectiveValue === undefined) continue
      const updates = resolvedNumericBindingUpdate(field, effectiveValue)
      if (!updates) continue
      if (isSizeField(field) && sameSize(node[field], effectiveValue)) {
        addSizeField(sizeBindings.leftToConstraints, node.id, field)
        continue
      }
      if (isSizeField(field)) {
        Object.assign(
          updates,
          sizeFollowingLockedRatio(graph, node, field, effectiveValue, overridden)
        )
      }
      bindings.push({ node, field, updates })
    }
  }
  applyBindingUpdates(graph, bindings, saved, sizeBindings)
}

/** Writes the resolved updates parents first, batching a layer's field updates between sizes. */
function applyBindingUpdates(
  graph: SceneGraph,
  bindings: readonly LayoutBinding[],
  saved: SavedBoxes,
  sizeBindings: SizeBindings
): void {
  const byNode = new Map<SceneNode, LayoutBinding[]>()
  for (const binding of bindings) {
    const own = byNode.get(binding.node)
    if (own) own.push(binding)
    else byNode.set(binding.node, [binding])
  }
  const ordered = [...byNode.keys()]
  const depths = new Map<SceneNode, number>()
  for (const node of ordered) depths.set(node, depthOf(graph, node))
  ordered.sort((left, right) => (depths.get(left) ?? 0) - (depths.get(right) ?? 0))
  for (const node of ordered) {
    let combined: Partial<SceneNode> | undefined
    const flush = (): void => {
      if (!combined) return
      graph.updateNode(node.id, combined)
      combined = undefined
    }
    for (const { field, updates } of byNode.get(node) ?? []) {
      if (isSizeField(field)) {
        flush()
        resizeWithConstraints(graph, node, updates, saved, sizeBindings)
      } else if (!combined) {
        combined = { ...updates }
      } else {
        Object.assign(combined, updates)
      }
    }
    flush()
  }
}
