import { expect, test } from 'bun:test'

import { SceneGraph } from '@open-pencil/scene-graph'

test('reorders children in one batch like inserting each moved child, with the same events', () => {
  const first = new SceneGraph()
  const second = new SceneGraph()
  const build = (graph: SceneGraph) => {
    const page = graph.getPages()[0].id
    const parent = graph.createNode('FRAME', page, { name: 'Parent' })
    const other = graph.createNode('FRAME', page, { name: 'Other' })
    const a = graph.createNode('RECTANGLE', parent.id, { name: 'A' })
    const b = graph.createNode('RECTANGLE', parent.id, { name: 'B' })
    const c = graph.createNode('RECTANGLE', parent.id, { name: 'C' })
    const d = graph.createNode('RECTANGLE', other.id, { name: 'D' })
    return { parent, other, a, b, c, d }
  }
  const left = build(first)
  const right = build(second)
  const order = [left.c.id, left.d.id, left.a.id]
  const rightOrder = [right.c.id, right.d.id, right.a.id]
  type ReorderEvent = [id: string, parentId: string, index: number, previousParentId: string | null]
  const eventsLeft: ReorderEvent[] = []
  const eventsRight: ReorderEvent[] = []
  first.onNodeEvents({
    reordered: (id, parentId, index, previousParentId) =>
      eventsLeft.push([id, parentId, index, previousParentId])
  })
  second.onNodeEvents({
    reordered: (id, parentId, index, previousParentId) =>
      eventsRight.push([id, parentId, index, previousParentId])
  })
  for (const [index, childId] of order.entries()) {
    if (first.getNode(left.parent.id)?.childIds[index] !== childId) {
      first.insertChildAt(childId, left.parent.id, index)
    }
  }
  second.reorderChildren(right.parent.id, rightOrder)
  const names = (graph: SceneGraph, ids: readonly string[]) =>
    ids.map((id) => graph.getNode(id)?.name)
  const trace = (graph: SceneGraph, events: ReorderEvent[]) =>
    events.map(([id, parentId, index, previousParentId]) => [
      graph.getNode(id)?.name,
      graph.getNode(parentId)?.name,
      index,
      previousParentId === null ? null : (graph.getNode(previousParentId)?.name ?? null)
    ])
  expect(names(second, second.getNode(right.parent.id)?.childIds ?? [])).toEqual(
    names(first, first.getNode(left.parent.id)?.childIds ?? [])
  )
  expect(names(second, second.getNode(right.parent.id)?.childIds ?? [])).toEqual([
    'C',
    'D',
    'A',
    'B'
  ])
  expect(names(second, second.getNode(right.other.id)?.childIds ?? [])).toEqual([])
  expect(second.getNode(right.d.id)?.parentId).toBe(right.parent.id)
  expect(trace(second, eventsRight)).toEqual(trace(first, eventsLeft))
})
