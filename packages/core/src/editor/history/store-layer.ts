import { isEqual } from 'es-toolkit'

import type { NodeType, SceneNode, SourceMetadata } from '@open-pencil/scene-graph'
import { copySourceMetadataState } from '@open-pencil/scene-graph/copy'
import { cloneInstanceOverrideState } from '@open-pencil/scene-graph/instances/overrides'
import { createDefaultNode } from '@open-pencil/scene-graph/node-defaults'

import type { StoredLayer } from './document-change'

const defaultNodeCache = new Map<NodeType, SceneNode>()

/** The defaults a new layer of `type` starts with, kept once per type for comparing stored layers. */
function defaultNodeFor(type: NodeType): SceneNode {
  let defaults = defaultNodeCache.get(type)
  if (!defaults) {
    defaults = createDefaultNode(() => '', type)
    defaultNodeCache.set(type, defaults)
  }
  return defaults
}

function isEmptyRecord(record: object): boolean {
  for (const key in record) if (Object.hasOwn(record, key)) return false
  return true
}

function isDefaultSource(source: SourceMetadata): boolean {
  const { fig } = source
  return (
    source.format === null &&
    source.id === null &&
    source.orderKey === null &&
    source.editedFields.length === 0 &&
    fig.rawSize === null &&
    fig.rawTransform === null &&
    fig.layout === null &&
    isEmptyRecord(fig.rawNodeFields) &&
    fig.symbolOverrides.length === 0 &&
    fig.componentPropAssignments.length === 0 &&
    fig.hiddenSlotAssignments.length === 0 &&
    fig.derivedSymbolData.length === 0 &&
    fig.derivedSymbolDataLayoutVersion === null &&
    fig.uniformScaleFactor === null
  )
}

function sameDefaultValue(value: unknown, fallback: unknown): boolean {
  return Object.is(value, fallback) || isEqual(value, fallback)
}

function isDefaultField(node: SceneNode, key: keyof SceneNode, defaults: SceneNode): boolean {
  switch (key) {
    case 'id':
    case 'type':
    case 'parentId':
    case 'childIds':
      return true
    case 'source':
      return isDefaultSource(node.source)
    case 'instanceOverrides':
      return node.instanceOverrides.self.size === 0 && node.instanceOverrides.descendants.size === 0
    case 'keyframeTracks':
      return isEmptyRecord(node.keyframeTracks)
    case 'motionPresets':
      return node.motionPresets.length === 0
    default:
      return sameDefaultValue(node[key], defaults[key])
  }
}

function storedValue(node: SceneNode, key: keyof SceneNode): unknown {
  if (key === 'source') return copySourceMetadataState(node.source)
  if (key === 'instanceOverrides') return cloneInstanceOverrideState(node.instanceOverrides)
  return node[key]
}

/** A copy of `node` that leaves out the fields a new layer of its type starts with. */
export function storeLayer(
  node: SceneNode,
  keys?: readonly (keyof SceneNode)[] | null
): StoredLayer {
  const defaults = defaultNodeFor(node.type)
  const stored: StoredLayer = {
    id: node.id,
    type: node.type,
    parentId: node.parentId,
    childIds: [...node.childIds]
  }
  if (keys) {
    let sawSource = false
    let sawOverrides = false
    for (const key of keys) {
      if (key === 'id' || key === 'type' || key === 'parentId' || key === 'childIds') continue
      if (key === 'source') {
        sawSource = true
        if (isDefaultSource(node.source)) continue
      } else if (key === 'instanceOverrides') {
        sawOverrides = true
        if (node.instanceOverrides.self.size === 0 && node.instanceOverrides.descendants.size === 0)
          continue
      } else if (isDefaultField(node, key, defaults)) {
        continue
      }
      Reflect.set(stored, key, storedValue(node, key))
    }
    // Marking a field edited updates source metadata without reporting a `source` key of its own.
    if (!sawSource && !isDefaultSource(node.source)) {
      Reflect.set(stored, 'source', storedValue(node, 'source'))
    }
    if (
      !sawOverrides &&
      (node.instanceOverrides.self.size > 0 || node.instanceOverrides.descendants.size > 0)
    ) {
      Reflect.set(stored, 'instanceOverrides', storedValue(node, 'instanceOverrides'))
    }
    return stored
  }
  for (const key of Object.keys(node) as (keyof SceneNode)[]) {
    if (isDefaultField(node, key, defaults)) continue
    Reflect.set(stored, key, storedValue(node, key))
  }
  return stored
}
