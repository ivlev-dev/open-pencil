import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { LAYOUT_NEUTRAL_FIELDS } from '@open-pencil/scene-graph/fields'

interface GraphRevision {
  version: number
  layoutVersion: number
}

/** Fields whose writes never move or resize a layer, so layout need not run again for them. */
const NON_LAYOUT_FIELDS: ReadonlySet<string> = new Set<string>([
  ...LAYOUT_NEUTRAL_FIELDS,
  'fills',
  'strokes',
  'effects',
  'opacity',
  'blendMode'
])

const revisions = new WeakMap<SceneGraph, GraphRevision>()

function bumpBoth(revision: GraphRevision): void {
  revision.version++
  revision.layoutVersion++
}

function revisionOf(graph: SceneGraph): GraphRevision {
  let revision = revisions.get(graph)
  if (revision) return revision
  const created: GraphRevision = { version: 0, layoutVersion: 0 }
  const before = (_node: SceneNode, keys?: readonly (keyof SceneNode)[]) => {
    created.version++
    if (!keys || keys.some((key) => !NON_LAYOUT_FIELDS.has(key))) created.layoutVersion++
  }
  graph.observeNodeChanges({
    before,
    created: () => bumpBoth(created),
    previewed: () => bumpBoth(created),
    beforeRecord: () => bumpBoth(created)
  })
  revisions.set(graph, created)
  revision = created
  return revision
}

/** A counter that changes whenever any layer of `graph` changes, created included. */
export function graphVersion(graph: SceneGraph): number {
  return revisionOf(graph).version
}

/** The version of the graph's layout inputs, which ignores paint and metadata only edits. */
export function graphLayoutVersion(graph: SceneGraph): number {
  return revisionOf(graph).layoutVersion
}
