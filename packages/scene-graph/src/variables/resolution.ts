import type { SceneGraph } from '../graph'
import { isSharedEmpty } from '../node-defaults'
import type { Color } from '../primitives'
import type { Variable, VariableLiteral, VariableType, VariableValue } from '../types'
import { MAX_FORMULA_DEPTH, VariableFormulaError } from './formula/tree'
import { resolveVariableValue, variableValueReferences } from './value'

function defaultModeId(graph: SceneGraph, collectionId: string): string {
  return graph.variableCollections.get(collectionId)?.defaultModeId ?? ''
}

/**
 * The mode a node is in for a collection: the nearest explicit mode on it or an ancestor (the page
 * included), else the collection's default, as Figma resolves it.
 */
export function getNodeVariableModeId(
  graph: SceneGraph,
  nodeId: string,
  collectionId: string
): string {
  return (
    getNodeExplicitVariableModeId(graph, nodeId, collectionId) ?? defaultModeId(graph, collectionId)
  )
}

/**
 * Whether a mode set for a collection still picks one of its modes. A layer keeps a mode its
 * collection removed, as Figma keeps it, and resolves as if none were set (live-verified); a
 * collection the document does not hold, such as an unloaded library's, keeps every mode.
 */
export function collectionHoldsMode(
  graph: SceneGraph,
  collectionId: string,
  modeId: string
): boolean {
  const collection = graph.variableCollections.get(collectionId)
  return !collection || collection.modes.some((mode) => mode.modeId === modeId)
}

interface ImportedModeAncestors {
  epoch: number
  byNode: Map<string, string | null>
}

const importedModeAncestors = new WeakMap<SceneGraph, ImportedModeAncestors>()

/** Releases the mode-ancestor cache an import filled, once the loaded layers no longer read it. */
export function clearImportedModeCache(graph: SceneGraph): void {
  importedModeAncestors.delete(graph)
}

/** The nearest node above `nodeId` whose own `variableModes` is not empty, memoized per import. */
function nearestModeAncestor(
  graph: SceneGraph,
  nodeId: string,
  cache: ImportedModeAncestors
): string | null {
  const path: string[] = []
  let currentId: string | null = nodeId
  let found: string | null = null
  while (currentId !== null) {
    const known = cache.byNode.get(currentId)
    if (known !== undefined) {
      found = known
      break
    }
    path.push(currentId)
    const current = graph.nodes.get(currentId)
    if (!current) break
    if (!isSharedEmpty(current.variableModes)) {
      found = currentId
      break
    }
    currentId = current.parentId
  }
  for (const id of path) cache.byNode.set(id, found)
  return found
}

/** The nearest mode set on a node or an ancestor for a collection, or null where none is. */
export function getNodeExplicitVariableModeId(
  graph: SceneGraph,
  nodeId: string,
  collectionId: string
): string | null {
  if (graph.isApplyingImportedState) {
    let cache = importedModeAncestors.get(graph)
    if (!cache || cache.epoch !== graph.importedStateEpoch) {
      cache = { epoch: graph.importedStateEpoch, byNode: new Map() }
      importedModeAncestors.set(graph, cache)
    }
    let currentId: string | null = nodeId
    while (currentId !== null) {
      const current = graph.nodes.get(currentId)
      if (!current) break
      if (!isSharedEmpty(current.variableModes)) {
        const modeId = current.variableModes[collectionId]
        if (modeId && collectionHoldsMode(graph, collectionId, modeId)) return modeId
      }
      currentId = current.parentId ? nearestModeAncestor(graph, current.parentId, cache) : null
    }
    return null
  }
  let node = graph.nodes.get(nodeId)
  while (node) {
    if (!isSharedEmpty(node.variableModes)) {
      const modeId = node.variableModes[collectionId]
      if (modeId && collectionHoldsMode(graph, collectionId, modeId)) return modeId
    }
    node = node.parentId ? graph.nodes.get(node.parentId) : undefined
  }
  return null
}

/** Collections resolving through one variable, reused while an import resolves many layers. */
const importedCollections = new WeakMap<SceneGraph, Map<string, Set<string>>>()

function collectionsOfVariable(graph: SceneGraph, variableId: string): Set<string> {
  if (!graph.isApplyingImportedState) return collectionsResolving(graph, [variableId])
  let cache = importedCollections.get(graph)
  if (!cache) {
    cache = new Map()
    importedCollections.set(graph, cache)
  }
  let collections = cache.get(variableId)
  if (!collections) {
    collections = collectionsResolving(graph, [variableId])
    cache.set(variableId, collections)
  }
  return collections
}

/**
 * The collections whose modes decide what these variables resolve to: their own, and those of the
 * variables they alias, at any depth and in any mode.
 */
export function collectionsResolving(
  graph: SceneGraph,
  variableIds: Iterable<string>
): Set<string> {
  const pending: string[] = []
  const seen = new Set<string>()
  const collections = new Set<string>()
  for (const id of variableIds) {
    if (seen.has(id)) continue
    seen.add(id)
    pending.push(id)
  }
  while (pending.length > 0) {
    const id = pending.pop() as string
    const variable = graph.variables.get(id)
    if (!variable) continue
    collections.add(variable.collectionId)
    const values = variable.valuesByMode
    for (const mode in values) {
      if (!Object.hasOwn(values, mode)) continue
      const value = values[mode]
      if (typeof value !== 'object') continue
      if ('aliasId' in value) {
        if (!seen.has(value.aliasId)) {
          seen.add(value.aliasId)
          pending.push(value.aliasId)
        }
        continue
      }
      if (!('expression' in value)) continue
      for (const reference of variableValueReferences(value)) {
        if (seen.has(reference)) continue
        seen.add(reference)
        pending.push(reference)
      }
    }
  }
  return collections
}

export function resolveVariable(
  graph: SceneGraph,
  variableId: string,
  modeId?: string,
  visited?: Set<string>
): VariableLiteral | undefined {
  const initial = graph.variables.get(variableId)
  return resolveInModes(
    graph,
    variableId,
    (collectionId) =>
      modeId && initial?.collectionId === collectionId
        ? modeId
        : defaultModeId(graph, collectionId),
    visited
  )
}

export class VariableResolutionError extends VariableFormulaError {
  override name = 'VariableResolutionError'
  constructor(
    readonly code: 'cycle' | 'depth' | 'missing-variable' | 'missing-value' | 'type' | 'non-finite',
    readonly variableId: string,
    message: string
  ) {
    super(message)
  }
}

/** Whether a resolved value is one a variable of this type gives. */
function fitsType(value: VariableValue, type: VariableType): value is VariableLiteral {
  if (type === 'COLOR') return typeof value === 'object' && 'r' in value
  if (type === 'EASING') return typeof value === 'object' && 'easing' in value
  if (type === 'BOOLEAN') return typeof value === 'boolean'
  if (type === 'STRING') return typeof value === 'string'
  return typeof value === 'number'
}

/**
 * Resolve a draft or saved definition with identical mode, dependency and error semantics. A
 * memo shares values between lookups in one mode context; without one, nothing is cached.
 */
export function resolveVariableInModes(
  graph: SceneGraph,
  variableId: string,
  modeFor: (collectionId: string) => string,
  visiting = new Set<string>(),
  memo?: Map<string, VariableLiteral>,
  overrides?: ReadonlyMap<string, VariableValue>
): VariableLiteral {
  const cached = memo?.get(variableId)
  if (cached !== undefined) return cached
  if (visiting.has(variableId))
    throw new VariableResolutionError('cycle', variableId, 'Circular variable reference')
  if (visiting.size >= MAX_FORMULA_DEPTH)
    throw new VariableResolutionError('depth', variableId, 'Too many linked variables')
  const variable = graph.variables.get(variableId)
  if (!variable)
    throw new VariableResolutionError(
      'missing-variable',
      variableId,
      `Missing variable: ${variableId}`
    )
  const value =
    overrides?.get(variableId) ??
    variableValueInMode(graph, variable, modeFor(variable.collectionId))
  if (value === undefined)
    throw new VariableResolutionError(
      'missing-value',
      variableId,
      `Missing value: ${variable.name}`
    )
  return evaluateDefinition(graph, variable, value, modeFor, visiting, memo, overrides)
}

/** Resolve one variable's definition in its mode context, its dependencies in theirs. */
function evaluateDefinition(
  graph: SceneGraph,
  variable: Variable,
  value: VariableValue,
  modeFor: (collectionId: string) => string,
  visiting: Set<string>,
  memo?: Map<string, VariableLiteral>,
  overrides?: ReadonlyMap<string, VariableValue>
): VariableLiteral {
  const variableId = variable.id
  visiting.add(variableId)
  try {
    const result = resolveVariableValue(value, (id) =>
      resolveVariableInModes(graph, id, modeFor, visiting, memo, overrides)
    )
    if (result === undefined || !fitsType(result, variable.type))
      throw new VariableResolutionError('type', variableId, `Wrong result type: ${variable.name}`)
    if (typeof result === 'number' && !Number.isFinite(result))
      throw new VariableResolutionError(
        'non-finite',
        variableId,
        `Non-finite value: ${variable.name}`
      )
    // Failures can depend on the current path's depth. Only completed values are reusable.
    memo?.set(variableId, result)
    return result
  } finally {
    visiting.delete(variableId)
  }
}

/**
 * What the canvas draws for a variable, or nothing when it cannot be resolved. Literals and alias
 * chains, which most bindings are, resolve in a loop; an expression on the way takes the full
 * resolver, whose diagnostics the canvas does not need.
 */
function resolveInModes(
  graph: SceneGraph,
  variableId: string,
  modeFor: (collectionId: string) => string,
  visiting?: Set<string>,
  memo?: Map<string, VariableLiteral>
): VariableLiteral | undefined {
  const cached = memo?.get(variableId)
  if (cached !== undefined) return cached
  const initial = graph.variables.get(variableId)
  if (!initial) return undefined
  let id = variableId
  for (let depth = visiting?.size ?? 0; depth < MAX_FORMULA_DEPTH; depth++) {
    const variable = id === variableId ? initial : graph.variables.get(id)
    if (!variable || visiting?.has(id)) return undefined
    const value = variableValueInMode(graph, variable, modeFor(variable.collectionId))
    if (typeof value === 'object' && 'aliasId' in value) {
      id = value.aliasId
      continue
    }
    const result =
      typeof value === 'object' && 'expression' in value
        ? resolveExpression(graph, variable, value, modeFor, visiting, memo)
        : value
    return drawable(result, initial.type)
  }
  return undefined
}

/** A formula shares its dependencies' values for the length of one resolution. */
function resolveExpression(
  graph: SceneGraph,
  variable: Variable,
  value: VariableValue,
  modeFor: (collectionId: string) => string,
  visiting?: Set<string>,
  memo?: Map<string, VariableLiteral>
): VariableLiteral | undefined {
  try {
    return evaluateDefinition(
      graph,
      variable,
      value,
      modeFor,
      visiting ?? new Set(),
      memo ?? new Map()
    )
  } catch {
    return undefined
  }
}

/** A resolved value the canvas can draw for a variable of this type, or nothing. */
function drawable(value: VariableValue | undefined, type: Variable['type']) {
  if (value === undefined || !fitsType(value, type)) return undefined
  return typeof value === 'number' && !Number.isFinite(value) ? undefined : value
}

/** Shared mode fallback for canvas resolution and formula draft validation. */
export function variableValueInMode(
  graph: SceneGraph,
  variable: Variable,
  modeId: string
): VariableValue | undefined {
  const values = variable.valuesByMode
  if (Object.hasOwn(values, modeId)) return values[modeId]
  const defaultMode = graph.variableCollections.get(variable.collectionId)?.defaultModeId ?? ''
  if (Object.hasOwn(values, defaultMode)) return values[defaultMode]
  return Object.values(values).at(0)
}

export type NodeVariableResolver = (
  nodeId: string,
  variableId: string
) => VariableLiteral | undefined

/** One read/reconcile operation only: equal mode contexts share results, edits start a new cache. */
export function createBatchVariableResolver(graph: SceneGraph): NodeVariableResolver {
  const collections = [...graph.variableCollections.keys()]
  const contexts = new Map<string, Map<string, VariableLiteral>>()
  return (nodeId, variableId) => {
    const modes = collections.map((id) => getNodeVariableModeId(graph, nodeId, id))
    const key = JSON.stringify(modes)
    let memo = contexts.get(key)
    if (!memo) {
      memo = new Map()
      contexts.set(key, memo)
    }
    return resolveInModes(
      graph,
      variableId,
      (id) => modes[collections.indexOf(id)] ?? '',
      undefined,
      memo
    )
  }
}

export function resolveColorVariable(graph: SceneGraph, variableId: string): Color | undefined {
  const value = resolveVariable(graph, variableId)
  if (value && typeof value === 'object' && 'r' in value) return value
  return undefined
}

export function resolveNumberVariable(graph: SceneGraph, variableId: string): number | undefined {
  const value = resolveVariable(graph, variableId)
  return typeof value === 'number' ? value : undefined
}

export function resolveColorVariableForNode(
  graph: SceneGraph,
  nodeId: string,
  variableId: string
): Color | undefined {
  const value = resolveVariableForNode(graph, nodeId, variableId)
  if (value && typeof value === 'object' && 'r' in value) return value
  return undefined
}

export function resolveNumberVariableForNode(
  graph: SceneGraph,
  nodeId: string,
  variableId: string
): number | undefined {
  const value = resolveVariableForNode(graph, nodeId, variableId)
  return typeof value === 'number' ? value : undefined
}

/** A variable's value in the mode a node is in, aliases followed. */
export function resolveVariableForNode(
  graph: SceneGraph,
  nodeId: string,
  variableId: string
): VariableLiteral | undefined {
  return resolveInModes(graph, variableId, (collectionId) =>
    getNodeVariableModeId(graph, nodeId, collectionId)
  )
}

/** Resolves variables for one node, sharing the modes its collections resolve in. */
export interface NodeBindingResolver {
  resolve(variableId: string): VariableLiteral | undefined
  color(variableId: string): Color | undefined
  number(variableId: string): number | undefined
  string(variableId: string): string | undefined
  /** The explicit modes of the collections a variable resolves through. */
  explicitModes(variableId: string): Record<string, string | null>
}

/**
 * A resolver for many reads on one layer in one pass, such as a layer's bound fields: its
 * ancestor modes are looked up once per collection instead of per field, as is the walk that
 * collects the collections a variable resolves through.
 */
export function createNodeVariableResolver(graph: SceneGraph, nodeId: string): NodeBindingResolver {
  const modes = new Map<string, string>()
  const explicit = new Map<string, string | null>()
  const collections = new Map<string, Record<string, string | null>>()
  const modeFor = (collectionId: string): string => {
    let mode = modes.get(collectionId)
    if (mode === undefined) {
      mode = getNodeVariableModeId(graph, nodeId, collectionId)
      modes.set(collectionId, mode)
    }
    return mode
  }
  const explicitMode = (collectionId: string): string | null => {
    let mode = explicit.get(collectionId)
    if (mode === undefined) {
      mode = getNodeExplicitVariableModeId(graph, nodeId, collectionId)
      explicit.set(collectionId, mode)
    }
    return mode
  }
  const resolve = (variableId: string): VariableLiteral | undefined =>
    resolveInModes(graph, variableId, modeFor)
  return {
    resolve,
    color(variableId) {
      const value = resolve(variableId)
      return value && typeof value === 'object' && 'r' in value ? value : undefined
    },
    number(variableId) {
      const value = resolve(variableId)
      return typeof value === 'number' ? value : undefined
    },
    string(variableId) {
      const value = resolve(variableId)
      return typeof value === 'string' ? value : undefined
    },
    explicitModes(variableId) {
      let result = collections.get(variableId)
      if (result === undefined) {
        result = {}
        for (const collectionId of collectionsOfVariable(graph, variableId))
          result[collectionId] = explicitMode(collectionId)
        collections.set(variableId, result)
      }
      return result
    }
  }
}

export function resolveStringVariableForNode(
  graph: SceneGraph,
  nodeId: string,
  variableId: string
): string | undefined {
  const value = resolveVariableForNode(graph, nodeId, variableId)
  return typeof value === 'string' ? value : undefined
}
