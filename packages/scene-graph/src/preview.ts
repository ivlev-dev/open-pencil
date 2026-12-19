import { SIZE_FIELDS, TRANSFORM_FIELDS } from './fields/geometry'
import { textCacheInvalidationChanges } from './text/picture'
import type { SceneNode } from './types'
import { normalizeVectorNetwork } from './vector-network'

export type NodePreviewObserver = (node: SceneNode, changes: Partial<SceneNode>) => void

type PreviewGraph = {
  nodes: Map<string, SceneNode>
  positionPreviewVersion: number
  clearAbsPosCache: () => void
}

const LAYOUT_AFFECTING_KEYS = new Set<string>([
  ...TRANSFORM_FIELDS,
  ...SIZE_FIELDS,
  'parentId',
  'childIds',
  'layoutMode',
  'layoutDirection',
  'layoutWrap',
  'primaryAxisSizing',
  'counterAxisSizing',
  'itemSpacing',
  'counterAxisSpacing',
  'paddingTop',
  'paddingRight',
  'paddingBottom',
  'paddingLeft',
  'layoutGrow',
  'layoutAlignSelf',
  'layoutPositioning',
  'minWidth',
  'maxWidth',
  'minHeight',
  'maxHeight',
  'visible',
  'text',
  'fontSize',
  'lineHeight',
  'letterSpacing',
  'styleRuns',
  'textAutoResize'
])

export function updateNodePreview(
  graph: PreviewGraph,
  id: string,
  changes: Partial<SceneNode>,
  beforeUpdate?: NodePreviewObserver
): Partial<SceneNode> | null {
  const node = graph.nodes.get(id)
  if (!node) return null
  let filtered: Partial<SceneNode> | undefined
  for (const key in changes) {
    if (changes[key as keyof SceneNode] === undefined) {
      filtered ??= { ...changes }
      Reflect.deleteProperty(filtered, key)
    }
  }
  if (filtered) changes = filtered
  let unchanged = true
  for (const key in changes) {
    if (node[key as keyof SceneNode] !== changes[key as keyof SceneNode]) {
      unchanged = false
      break
    }
  }
  if (unchanged) return null
  let affectsLayout = false
  for (const key in changes) {
    if (LAYOUT_AFFECTING_KEYS.has(key)) {
      affectsLayout = true
      break
    }
  }
  if (affectsLayout) graph.clearAbsPosCache()
  let normalizedChanges = changes
  if (node.type === 'TEXT') {
    const invalidated = textCacheInvalidationChanges(node, changes)
    if (Object.keys(invalidated).length > 0) {
      normalizedChanges = { ...invalidated, ...changes }
    }
  }
  if (changes.vectorNetwork) {
    normalizedChanges = {
      ...normalizedChanges,
      vectorNetwork: normalizeVectorNetwork(changes.vectorNetwork)
    }
  }
  beforeUpdate?.(node, normalizedChanges)
  graph.positionPreviewVersion++
  Object.assign(node, normalizedChanges)
  return normalizedChanges
}
