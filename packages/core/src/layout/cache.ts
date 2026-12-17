import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { computeAccurateBounds, geometryBlobBounds } from '@open-pencil/scene-graph/geometry'

/**
 * Reuses a layout pass when neither the graph nor any layout input changed since it ran. Graph
 * mutations bump a revision through the change observer; inputs written straight into a node,
 * the preview path included, are caught by a fingerprint of the fields layout reads. Subtrees
 * whose layout measures text, routes connectors, or fits a shape with text depend on state
 * outside the graph, so they are never cached.
 */

interface LayoutCacheEntry {
  revision: number
  epoch: number
  hi: number
  lo: number
}

/** State layout reads that lives outside a layer's own fields, such as Hug placement memory. */
let cacheEpoch = 0

export function invalidateAllLayoutCaches(): void {
  cacheEpoch++
}

export function invalidateLayoutCache(graph: SceneGraph): void {
  const cache = caches.get(graph)
  if (cache) cache.revision++
}

interface GraphLayoutCache {
  revision: number
  entries: Map<string, LayoutCacheEntry>
}

const caches = new WeakMap<SceneGraph, GraphLayoutCache>()

function cacheOf(graph: SceneGraph): GraphLayoutCache {
  let cache = caches.get(graph)
  if (!cache) {
    const created: GraphLayoutCache = { revision: 0, entries: new Map() }
    const bump = () => {
      created.revision++
    }
    graph.observeNodeChanges({
      before: bump,
      created: bump,
      previewed: bump,
      beforeRecord: bump
    })
    cache = created
    caches.set(graph, cache)
  }
  return cache
}

const NUMBER_BUFFER = new Float64Array(1)
const NUMBER_BITS = new Uint32Array(NUMBER_BUFFER.buffer)
const HI_PRIME = 0x01000193
const LO_PRIME = 0x85ebca6b

let hashHi = 0
let hashLo = 0

function mixCode(code: number): void {
  hashHi = Math.imul(hashHi ^ code, HI_PRIME)
  hashLo = Math.imul(hashLo ^ code, LO_PRIME)
}

function mixNumber(value: number): void {
  NUMBER_BUFFER[0] = value
  hashHi = Math.imul(hashHi ^ NUMBER_BITS[0], HI_PRIME)
  hashLo = Math.imul(hashLo ^ NUMBER_BITS[1], LO_PRIME)
}

function mixOptionalNumber(value: number | null | undefined): void {
  if (value === null || value === undefined) {
    mixCode(0)
    return
  }
  mixCode(1)
  mixNumber(value)
}

const NAME_CODES = new Map<string, number>()
let nextNameCode = 1

function mixName(value: string | null | undefined): void {
  if (value === null || value === undefined) {
    mixCode(0)
    return
  }
  let code = NAME_CODES.get(value)
  if (code === undefined) {
    code = nextNameCode++
    NAME_CODES.set(value, code)
  }
  mixCode(code)
}

function mixRelative(relative: SceneNode['relativeWidth']): void {
  if (!relative) {
    mixCode(0)
    return
  }
  mixCode(1)
  mixName(relative.basis)
  mixNumber(relative.percent)
}

function mixGuidedLayout(node: SceneNode): void {
  mixName(node.layoutWrap)
  mixName(node.primaryAxisAlign)
  mixName(node.counterAxisAlign)
  mixName(node.counterAxisAlignContent)
  mixName(node.primaryAxisSizing)
  mixName(node.counterAxisSizing)
  mixNumber(node.itemSpacing)
  mixOptionalNumber(node.counterAxisSpacing)
  mixNumber(node.paddingTop)
  mixNumber(node.paddingRight)
  mixNumber(node.paddingBottom)
  mixNumber(node.paddingLeft)
  mixCode(node.clipsContent ? 1 : 0)
  mixCode(node.shrinksPastPadding ? 1 : 0)
  mixCode(node.strokesIncludedInLayout ? 1 : 0)
  if (node.strokesIncludedInLayout) {
    const stroke = node.strokes.find((paint) => paint.visible)
    if (stroke) {
      mixCode(1)
      mixName(stroke.align)
      mixNumber(stroke.weight)
    } else {
      mixCode(0)
    }
    mixCode(node.independentStrokeWeights ? 1 : 0)
    mixNumber(node.borderTopWeight)
    mixNumber(node.borderRightWeight)
    mixNumber(node.borderBottomWeight)
    mixNumber(node.borderLeftWeight)
  }
  mixNumber(node.gridColumnGap)
  mixNumber(node.gridRowGap)
  mixTracks(node.gridTemplateColumns)
  mixTracks(node.gridTemplateRows)
}

function mixTracks(tracks: readonly SceneNode['gridTemplateColumns'][number][]): void {
  mixCode(tracks.length)
  if (tracks.length === 0) return
  for (const track of tracks) {
    mixName(track.sizing)
    mixNumber(track.value)
  }
}

function mixShapeGeometry(node: SceneNode): void {
  if (node.type === 'LINE' || node.type === 'VECTOR') {
    const network = node.vectorNetwork
    if (!network || network.vertices.length === 0) {
      mixCode(0)
      return
    }
    const bounds = computeAccurateBounds(network)
    mixCode(1)
    mixNumber(bounds.width)
    mixNumber(bounds.height)
    return
  }
  if (node.type === 'BOOLEAN_OPERATION' && node.childIds.length === 0) {
    const box = geometryBlobBounds(node.fillGeometry)
    const finite = box !== null && Number.isFinite(box.width) && Number.isFinite(box.height)
    mixCode(finite ? 1 : 0)
    if (box) {
      mixNumber(box.x)
      mixNumber(box.y)
      mixNumber(box.width)
      mixNumber(box.height)
    }
  }
}

function mixNode(node: SceneNode): void {
  mixName(node.type)
  mixNumber(node.x)
  mixNumber(node.y)
  mixNumber(node.width)
  mixNumber(node.height)
  mixNumber(node.rotation)
  mixNumber(node.skew)
  mixCode(node.flipX ? 1 : 0)
  mixCode(node.flipY ? 1 : 0)
  mixCode(node.visible ? 1 : 0)
  mixName(node.layoutMode)
  mixName(node.layoutDirection)
  mixName(node.layoutPositioning)
  mixNumber(node.layoutGrow)
  mixName(node.layoutAlignSelf)
  mixOptionalNumber(node.minWidth)
  mixOptionalNumber(node.maxWidth)
  mixOptionalNumber(node.minHeight)
  mixOptionalNumber(node.maxHeight)
  mixName(node.source.format)
  mixCode(node.source.editedFields.length)
  for (const field of node.source.editedFields) mixName(field)
  mixDerived(node)
  mixRelative(node.relativeWidth)
  mixRelative(node.relativeHeight)
  mixAspectRatio(node.targetAspectRatio)
  mixGridPosition(node.gridPosition)
  mixName(node.horizontalConstraint)
  mixName(node.verticalConstraint)
  if (node.layoutMode !== 'NONE') mixGuidedLayout(node)
  mixShapeGeometry(node)
  mixCode(node.childIds.length)
}

function mixDerived(node: SceneNode): void {
  const derived = node.derivedLayout
  if (!derived) {
    mixCode(0)
    return
  }
  mixCode(1)
  mixOptionalNumber(derived.x)
  mixOptionalNumber(derived.y)
  mixOptionalNumber(derived.width)
  mixOptionalNumber(derived.height)
}

function mixAspectRatio(ratio: SceneNode['targetAspectRatio']): void {
  if (!ratio) {
    mixCode(0)
    return
  }
  mixCode(1)
  mixNumber(ratio.x)
  mixNumber(ratio.y)
}

function mixGridPosition(position: SceneNode['gridPosition']): void {
  if (!position) {
    mixCode(0)
    return
  }
  mixCode(1)
  mixNumber(position.column)
  mixNumber(position.columnSpan)
  mixNumber(position.row)
  mixNumber(position.rowSpan)
}

interface FingerprintResult {
  hi: number
  lo: number
}

function sensitiveType(type: SceneNode['type']): boolean {
  return type === 'TEXT' || type === 'SHAPE_WITH_TEXT' || type === 'CONNECTOR'
}

function fingerprintSubtree(graph: SceneGraph, rootId: string): FingerprintResult | null {
  const root = graph.getNode(rootId)
  if (!root) return null
  const nodes: SceneNode[] = []
  for (
    let ancestor: SceneNode | undefined = root.parentId ? graph.getNode(root.parentId) : undefined;
    ancestor;
    ancestor = ancestor.parentId ? graph.getNode(ancestor.parentId) : undefined
  ) {
    if (sensitiveType(ancestor.type)) return null
    nodes.push(ancestor)
  }
  const stack: SceneNode[] = [root]
  for (let node = stack.pop(); node; node = stack.pop()) {
    if (sensitiveType(node.type)) return null
    nodes.push(node)
    const childIds = node.childIds
    for (let index = childIds.length - 1; index >= 0; index--) {
      const childId = childIds[index]
      const child = graph.getNode(childId)
      if (child) stack.push(child)
    }
  }
  hashHi = 0x811c9dc5
  hashLo = 0x9e3779b9
  for (const node of nodes) mixNode(node)
  return { hi: hashHi, lo: hashLo }
}

export function layoutCacheHit(graph: SceneGraph, key: string, rootId: string): boolean {
  const cache = caches.get(graph)
  if (!cache) return false
  const entry = cache.entries.get(key)
  if (!entry || entry.revision !== cache.revision || entry.epoch !== cacheEpoch) return false
  const fingerprint = fingerprintSubtree(graph, rootId)
  if (!fingerprint) return false
  return fingerprint.hi === entry.hi && fingerprint.lo === entry.lo
}

export function recordLayoutCache(graph: SceneGraph, key: string, rootId: string): void {
  const cache = cacheOf(graph)
  const fingerprint = fingerprintSubtree(graph, rootId)
  if (!fingerprint) {
    cache.entries.delete(key)
    return
  }
  cache.entries.set(key, {
    revision: cache.revision,
    epoch: cacheEpoch,
    hi: fingerprint.hi,
    lo: fingerprint.lo
  })
}
