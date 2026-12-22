import { isEqual } from 'es-toolkit/predicate'

import type { Effect as KiwiEffect, NodeChange, Paint } from '@open-pencil/kiwi/fig/codec'
import type { SceneGraph, SceneNode, VectorNetwork } from '@open-pencil/scene-graph'
import { scaleGeometryPaths } from '@open-pencil/scene-graph/copy'
import {
  assignmentOverrideField,
  bindingOverrideField,
  setInstanceOverride,
  variableModeOverrideField
} from '@open-pencil/scene-graph/instances/overrides'
import { SHAPE_ADDRESS } from '@open-pencil/scene-graph/motion'
import {
  isSharedEmpty,
  sharedEmptyList,
  sharedEmptyRecord
} from '@open-pencil/scene-graph/node-defaults'
import { EFFECT_BINDING_PROPERTIES, effectBindingField } from '@open-pencil/scene-graph/variables'
import { transformVectorNetwork } from '@open-pencil/scene-graph/vector-network'
import { samePlainValue } from '@open-pencil/std/equal'

import { nodeChangeToPropsParts, type NodeChangeParts } from '../node-change'
import { modeledEffectIndexes } from '../node-change/paint'
import { numericVariableBindingScales } from '../node-change/variable/bindings'
import { effectBindingScales, effectVariableBinding } from '../node-change/variable/effects'
import { variableModeLayer } from '../node-change/variable/maps'
import {
  recordVariableBindingClaims,
  occurrenceAssignmentScales,
  occurrenceScale
} from './bindings/variables'
import { OVERRIDE_FIELDS, type OverrideField, type RawOverrideField } from './fields'
import { resolveOccurrencePath } from './interpret'
import type { InstanceOccurrence } from './occurrence/types'
import { isClearedStyle } from './style/cleared'
import { symbolDataOf } from './types'

function occurrenceMetadata(current: InstanceOccurrence, converted: Partial<SceneNode>) {
  // Figma's own sibling key, so re-export keeps the order Figma saved.
  const orderKey = current.properties.parentIndex?.position ?? null
  const uniformScaleFactor = symbolDataOf(current.properties)?.uniformScaleFactor ?? null
  const source = converted.source
  if (source?.format === null) {
    // Occurrence conversion made this metadata object for the layer alone.
    source.orderKey = orderKey
    source.fig.uniformScaleFactor = uniformScaleFactor
    return source
  }
  return {
    format: null,
    id: null,
    orderKey,
    editedFields: sharedEmptyList<string>(),
    fig: {
      rawSize: null,
      rawTransform: null,
      rawNodeFields: sharedEmptyRecord<unknown>(),
      layout: source?.fig.layout ?? null,
      symbolOverrides: sharedEmptyList<unknown>(),
      componentPropAssignments: sharedEmptyList<unknown>(),
      hiddenSlotAssignments: sharedEmptyList<unknown>(),
      derivedSymbolData: sharedEmptyList<unknown>(),
      derivedSymbolDataLayoutVersion: null,
      uniformScaleFactor
    }
  } satisfies NonNullable<SceneNode['source']>
}

/**
 * Fields a layer keeps its own: its children, and state written in place, such as its source
 * metadata and its override maps.
 */
const OWN_FIELDS = new Set(['childIds', 'source', 'instanceOverrides'])

/** Maps and sets are written in place, so values holding them are never shared. */
function holdsCollections(value: unknown): boolean {
  if (value instanceof Map || value instanceof Set) return true
  if (value === null || typeof value !== 'object' || ArrayBuffer.isView(value)) return false
  for (const key in value)
    if (Object.hasOwn(value, key) && holdsCollections(Reflect.get(value, key))) return true
  return false
}

/**
 * Component layer values already found free of maps and sets. Every copy of a layer is compared
 * with the same component layer, so its values are walked once rather than once per copy.
 */
const shareable = new WeakSet<object>()

/** Deep equality for the plain JSON-like values layers hold, without a generic walker's bookkeeping. */
function sameValue(left: unknown, right: unknown): boolean {
  return samePlainValue(left, right, isEqual)
}

/** Whether a value equal to `original` may be replaced by it. */
function isShareable(original: object): boolean {
  if (shareable.has(original)) return true
  if (holdsCollections(original)) return false
  shareable.add(original)
  return true
}

/**
 * The object-valued fields of a source layer that may be shared. Every copy compares with the
 * same component layer, so its fields are listed once rather than for each copy.
 */
const shareableFields = new WeakMap<object, readonly string[]>()

function shareableFieldsOf(source: SceneNode): readonly string[] {
  let fields = shareableFields.get(source)
  if (!fields) {
    const names: string[] = []
    for (const field in source) {
      if (!Object.hasOwn(source, field) || OWN_FIELDS.has(field)) continue
      const value: unknown = Reflect.get(source, field)
      if (value === null || typeof value !== 'object') continue
      if (!isShareable(value)) continue
      names.push(field)
    }
    fields = names
    shareableFields.set(source, fields)
  }
  return fields
}

/**
 * A layer inside an instance holds what its component's layer holds unless an override changed
 * it. Each equal value is the component layer's own object rather than a copy, so a design kit's
 * many instances do not each repeat their components' paints, glyphs, and defaults. Values are
 * replaced, never written into, once loaded; loading writes only into fields a layer keeps.
 */
function shareUnchanged(node: SceneNode, source: SceneNode): void {
  for (const field of shareableFieldsOf(source)) {
    const value: unknown = Reflect.get(node, field)
    if (value === null || typeof value !== 'object') continue
    const original: unknown = Reflect.get(source, field)
    if (value === original || original === null || typeof original !== 'object') continue
    // Lists of different lengths differ, and two empty lists need no deep comparison.
    if (Array.isArray(value)) {
      if (!Array.isArray(original) || value.length !== original.length) continue
      if (value.length === 0) {
        Reflect.set(node, field, original)
        continue
      }
    } else if (Array.isArray(original)) continue
    // An equal value holds a map or set exactly where the component layer's does.
    if (!sameValue(value, original) || !isShareable(original)) continue
    Reflect.set(node, field, original)
  }
  // The layer's source metadata is its own, but the layout Figma saved for it is replaced whole,
  // never written into, and nearly always the component layer's.
  const layout = node.source.fig.layout
  const originalLayout = source.source.fig.layout
  if (layout && layout !== originalLayout && sameValue(layout, originalLayout))
    node.source.fig.layout = originalLayout
}

export interface MaterializedInstance {
  root: SceneNode
  /** Occurrence object identity distinguishes repeated uses of a source node. */
  nodes: ReadonlyMap<InstanceOccurrence, SceneNode>
}

/**
 * Materialize an interpreted tree. Population, sync and layout are the caller's to run.
 * Component IDs must refer to existing COMPONENT nodes in the destination graph.
 * Occurrence provenance stays in the returned map, not in fabricated FIG metadata.
 */
/** Outlines inherited from a component are drawn at its size; scale them to the instance's. */
function scaleInheritedOutlines(
  converted: Partial<SceneNode>,
  occurrence: InstanceOccurrence
): void {
  const scale = occurrence.inheritedOutlineScale
  if (!scale) return
  if (converted.fillGeometry) {
    converted.fillGeometry = scaleGeometryPaths(converted.fillGeometry, scale.fill.x, scale.fill.y)
  }
  if (converted.strokeGeometry) {
    converted.strokeGeometry = scaleGeometryPaths(
      converted.strokeGeometry,
      scale.stroke.x,
      scale.stroke.y
    )
  }
  // A path that changes shape plays at the instance's size, as its outline is drawn.
  const shape = converted.keyframeTracks?.[SHAPE_ADDRESS]
  if (shape && converted.keyframeTracks) {
    const scaled = [scale.fill.x, 0, 0, 0, scale.fill.y, 0, 0, 0, 1] as const
    converted.keyframeTracks = {
      ...converted.keyframeTracks,
      [SHAPE_ADDRESS]: {
        ...shape,
        keyframes: shape.keyframes.map((keyframe) =>
          keyframe.value.type === 'PATH'
            ? {
                ...keyframe,
                value: {
                  type: 'PATH',
                  value: transformVectorNetwork([...scaled], keyframe.value.value)
                }
              }
            : keyframe
        )
      }
    }
  }
}

/** What an occurrence tree needs beyond the graph it is written into. */
export interface MaterializeInstanceOptions {
  blobs?: Uint8Array[]
  /** Graph ids for occurrences a component definition already materialized. */
  sourceChildren?: ReadonlyMap<InstanceOccurrence, string>
  /** Nodes to update in place rather than create, keyed by occurrence. */
  existingNodes?: ReadonlyMap<InstanceOccurrence, SceneNode>
  /**
   * The id to create a layer under that is a record of its own, not a copy inside an instance:
   * its saved GUID, so it keeps one id across loads. Undefined creates it under a fresh id.
   */
  recordId?: (occurrence: InstanceOccurrence) => string | undefined
  /**
   * The motion a record's layer plays, read from records apart from it, such as its tracks, and
   * beside its path `own`, which a shape track is read onto.
   */
  motion?: (
    record: InstanceOccurrence['properties'],
    own: VectorNetwork | null
  ) => Partial<SceneNode>
}

/** A document or a variable is a resource record, never a node in an expansion. */
function assertMaterializableType(
  nodeType: 'DOCUMENT' | 'VARIABLE' | SceneNode['type']
): asserts nodeType is SceneNode['type'] {
  if (nodeType === 'DOCUMENT' || nodeType === 'VARIABLE') {
    throw new Error(`Cannot materialize ${nodeType} as an instance descendant`)
  }
}

export function materializeInstance(
  graph: SceneGraph,
  parentId: string,
  occurrence: InstanceOccurrence,
  components: ReadonlyMap<string, string>,
  options: MaterializeInstanceOptions = {}
): MaterializedInstance {
  const {
    blobs = [],
    sourceChildren = new Map(),
    existingNodes = new Map(),
    recordId,
    motion
  } = options
  if (!graph.getNode(parentId)) throw new Error('Missing materialization parent')
  const prepared = new Map<InstanceOccurrence, NodeChangeParts>()
  const validate = (current: InstanceOccurrence): void => {
    if (prepared.has(current)) throw new Error('Repeated or cyclic instance occurrence')
    const { nodeType, props } = nodeChangeToPropsParts(current.properties, blobs, 'occurrence')
    if (motion) Object.assign(props, motion(current.properties, props.vectorNetwork ?? null))
    scaleInheritedOutlines(props, current)
    if (nodeType === 'TEXT' && current.derivedSize) {
      props.derivedLayout = { width: current.derivedSize.x, height: current.derivedSize.y }
    }
    assertMaterializableType(nodeType)
    const existing = existingNodes.get(current)
    if (existing && (graph.getNode(existing.id) !== existing || existing.type !== nodeType)) {
      throw new Error(`Invalid preallocated occurrence ${current.sourceId}`)
    }
    prepared.set(current, { nodeType, props })
    const sourceChildId = sourceChildren.get(current)
    if (sourceChildId && graph.getNode(sourceChildId)?.type !== nodeType) {
      throw new Error(`Invalid source child for ${current.sourceId}`)
    }
    if (current.mainComponentId !== null) {
      const id = components.get(current.mainComponentId)
      if (!id || graph.getNode(id)?.type !== 'COMPONENT') {
        throw new Error(`Missing materialized component ${current.mainComponentId}`)
      }
    }
    for (const child of current.children) validate(child)
  }
  validate(occurrence)
  const nodes = new Map<InstanceOccurrence, SceneNode>(existingNodes)
  const applyBindingClaims = (
    current: InstanceOccurrence,
    node: SceneNode,
    owner?: SceneNode
  ): void => {
    if (!owner) return
    for (const claim of current.bindingClaims) {
      if (claim.origin === 'assignment' && claim.field === 'visible') {
        setInstanceOverride(owner.instanceOverrides, owner.id, node.id, 'visible', node.visible)
      }
    }
  }
  /**
   * A copy inside an instance takes the ID its place spells, as Figma names it: the instance it
   * sits in and its own GUID, `I<instance>;<GUID>`, a copy in a nested instance adding its GUID
   * to that instance's ID. A component's layers have GUIDs of their own, so no two copies in one
   * instance spell the same ID. Every reading of the file names the copy alike, whatever order
   * its pages load in, so the copy another reading sent to a room is the same layer as this one.
   * A place another layer took already gets a fresh ID.
   */
  const copyId = (current: InstanceOccurrence, instance: SceneNode): string | undefined => {
    const instanceId = instance.id
    const id = `${instanceId.startsWith('I') ? instanceId : `I${instanceId}`};${current.sourceId}`
    return graph.nodes.has(id) ? undefined : id
  }
  /** A record of its own takes its saved GUID, and a copy inside an instance its place's ID. */
  const createLayer = (
    current: InstanceOccurrence,
    nodeType: SceneNode['type'],
    parent: string,
    props: Partial<SceneNode>,
    owner: SceneNode | undefined
  ): SceneNode => {
    const id = owner ? copyId(current, owner) : recordId?.(current)
    return id
      ? graph.createNodeWithId(id, nodeType, parent, props)
      : graph.createNode(nodeType, parent, props)
  }
  // eslint-disable-next-line complexity -- one pass resolves a layer's identity, bindings, and claims
  const create = (current: InstanceOccurrence, parent: string, owner?: SceneNode): SceneNode => {
    const parts = prepared.get(current)
    if (!parts) throw new Error('Missing prepared occurrence')
    const { nodeType, props } = parts
    assertMaterializableType(nodeType)
    const metadata = occurrenceMetadata(current, props)
    // The prepared props belong to this occurrence alone, so write the occurrence's identity
    // onto the same object instead of copying every field with a rest.
    let variableBindingScales: Partial<Record<string, number>> | undefined
    const boundVariables = props.boundVariables
    if (boundVariables && !isSharedEmpty(boundVariables)) {
      for (const field in boundVariables) {
        if (Object.hasOwn(boundVariables, field)) {
          variableBindingScales = numericVariableBindingScales(
            boundVariables,
            current.layoutScale ?? 1,
            current.variableBindingScales
          )
          break
        }
      }
    }
    const bindingScales = props.variableBindingScales
    if (bindingScales && !isSharedEmpty(bindingScales)) {
      for (const field in bindingScales) {
        if (Object.hasOwn(bindingScales, field)) {
          const effectScales = effectBindingScales(
            bindingScales,
            current.scaleSavedInOwnEffectBindings
          )
          if (Object.keys(effectScales).length > 0)
            variableBindingScales = variableBindingScales
              ? { ...variableBindingScales, ...effectScales }
              : effectScales
          break
        }
      }
    }
    const propsWithIdentity = props
    propsWithIdentity.variableAssignmentScales = occurrenceAssignmentScales(current)
    propsWithIdentity.componentScale = occurrenceScale(current)
    propsWithIdentity.variableBindingScales =
      variableBindingScales && Object.keys(variableBindingScales).length > 0
        ? variableBindingScales
        : sharedEmptyRecord<number>()
    propsWithIdentity.componentId =
      current.mainComponentId === null
        ? (sourceChildren.get(current) ?? null)
        : components.get(current.mainComponentId)
    propsWithIdentity.source = metadata
    const existing = existingNodes.get(current)
    if (existing && existing.parentId !== parent) {
      throw new Error(`Preallocated occurrence has wrong parent ${current.sourceId}`)
    }
    const node = existing ?? createLayer(current, nodeType, parent, propsWithIdentity, owner)
    if (existing) graph.updateNode(existing.id, propsWithIdentity)
    const sharedSource = graph.getNode(sourceChildren.get(current) ?? '')
    if (sharedSource) shareUnchanged(node, sharedSource)
    nodes.set(current, node)
    if (existing && current !== occurrence && node.type === 'COMPONENT') return node
    applyBindingClaims(current, node, owner)
    recordOwnerAssignments(owner, node, current)
    const sourceChildId = sourceChildren.get(current)
    if (owner && current.mainComponentId !== null && sourceChildId) {
      setInstanceOverride(
        owner.instanceOverrides,
        owner.id,
        node.id,
        'sourceComponentId',
        sourceChildId
      )
      const sourceChild = graph.getNode(sourceChildId)
      if (sourceChild?.componentId !== node.componentId) {
        setInstanceOverride(
          owner.instanceOverrides,
          owner.id,
          node.id,
          'componentId',
          node.componentId
        )
      }
    }
    if (current.children.length > 0) {
      const ids: string[] = []
      const childOwner = node.type === 'INSTANCE' ? node : owner
      for (const child of current.children) ids.push(create(child, node.id, childOwner).id)
      node.childIds = ids
    } else if (existing) {
      node.childIds = sharedEmptyList()
    }
    return node
  }
  const root = create(occurrence, parentId)
  recordPropertyClaims(graph, nodes)
  return { root, nodes }
}

function recordOwnerAssignments(
  owner: SceneNode | undefined,
  node: SceneNode,
  occurrence: InstanceOccurrence
): void {
  if (!owner) return
  const ownerAssignedProperties = occurrence.ownerAssignedProperties
  if (!ownerAssignedProperties) return
  for (const propertyId of ownerAssignedProperties) {
    if (Object.hasOwn(node.componentPropertyAssignments, propertyId)) {
      setInstanceOverride(
        owner.instanceOverrides,
        owner.id,
        node.id,
        assignmentOverrideField(propertyId),
        node.componentPropertyAssignments[propertyId]
      )
    }
  }
}

/** Whether a raw claim actually carries the scene value its kind maps to. */
function claimApplies(field: OverrideField, value: unknown, target: SceneNode): boolean {
  if (field.kind === 'text')
    return typeof value === 'object' && value !== null && 'characters' in value
  // A text style claim names the style the layer took, or clears the component's; one that
  // resolved to neither, such as a library style missing here, is not claimed.
  if (field.kind === 'text-style') return Boolean(target.textStyleId) || isClearedStyle(value)
  return true
}

/**
 * A claimed paint carries its colour alias inside the paint, so the binding it declares is
 * part of the claim too; otherwise a later component sync restores the component's binding.
 */
function recordPaintBindingClaims(
  owner: SceneNode,
  target: SceneNode,
  scene: keyof SceneNode,
  paints: unknown
): void {
  if (!Array.isArray(paints)) return
  let declared = false
  for (const [index, paint] of paints.entries()) {
    const alias = (paint as Paint).colorVar?.value?.alias
    if (!alias) continue
    const field = bindingOverrideField(`${scene}/${index}/color`)
    setInstanceOverride(
      owner.instanceOverrides,
      owner.id,
      target.id,
      field,
      target.boundVariables[`${scene}/${index}/color`] ?? null
    )
    declared = true
  }
  if (declared) setInstanceOverride(owner.instanceOverrides, owner.id, target.id, 'boundVariables')
}

function recordVariableModeClaims(owner: SceneNode, target: SceneNode, claim: NodeChange): void {
  if (!claim.variableModeBySetMap) {
    return
  }
  for (const collection of variableModeLayer(claim).keys()) {
    const field = variableModeOverrideField(collection)
    setInstanceOverride(owner.instanceOverrides, owner.id, target.id, field)
  }
}

/** A claimed effect carries its properties' aliases, so its bindings are part of the claim too. */
function recordEffectBindingClaims(owner: SceneNode, target: SceneNode, effects: unknown): void {
  if (!Array.isArray(effects)) return
  let declared = false
  const indexes = modeledEffectIndexes(effects as KiwiEffect[])
  for (const [rawIndex, effect] of (effects as KiwiEffect[]).entries()) {
    const index = indexes[rawIndex]
    if (index === null) continue
    for (const property of EFFECT_BINDING_PROPERTIES) {
      if (!effectVariableBinding(effect, property)) {
        continue
      }
      const path = effectBindingField(index, property)
      setInstanceOverride(
        owner.instanceOverrides,
        owner.id,
        target.id,
        bindingOverrideField(path),
        target.boundVariables[path] ?? null
      )
      declared = true
    }
  }
  if (declared) setInstanceOverride(owner.instanceOverrides, owner.id, target.id, 'boundVariables')
}

const OVERRIDE_FIELD_KEYS = Object.keys(OVERRIDE_FIELDS) as RawOverrideField[]
const claimFieldsCache = new WeakMap<object, RawOverrideField[]>()

function claimFields(properties: object): RawOverrideField[] {
  let fields = claimFieldsCache.get(properties)
  if (!fields) {
    fields = OVERRIDE_FIELD_KEYS.filter((raw) => raw in properties)
    claimFieldsCache.set(properties, fields)
  }
  return fields
}

function recordPropertyClaims(
  graph: SceneGraph,
  nodes: ReadonlyMap<InstanceOccurrence, SceneNode>
): void {
  for (const [ownerOccurrence, owner] of nodes) {
    if (owner.type !== 'INSTANCE') continue
    for (const claim of ownerOccurrence.propertyClaims) {
      const targetOccurrence = resolveOccurrencePath(ownerOccurrence, claim.path)
      const target = nodes.get(targetOccurrence)
      if (!target) throw new Error('Unmaterialized property claim target')
      for (const raw of claimFields(claim.properties)) {
        const field = OVERRIDE_FIELDS[raw]
        if (!claimApplies(field, claim.properties[raw], target)) continue
        for (const scene of field.scene) {
          // Values are replaced rather than written into, so the override can share the layer's
          // value without cloning every claimed list or object.
          setInstanceOverride(owner.instanceOverrides, owner.id, target.id, scene, target[scene])
        }
        if (field.kind === 'paint')
          recordPaintBindingClaims(owner, target, field.scene[0], claim.properties[raw])
        if (raw === 'effects') recordEffectBindingClaims(owner, target, claim.properties[raw])
      }
      recordVariableBindingClaims(graph, owner, target, claim.properties)
      recordVariableModeClaims(owner, target, claim.properties)
    }
  }
}
