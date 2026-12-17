import { afterEach, describe, expect, test } from 'bun:test'

import { autoFrame, pageId, rect } from '#core-tests/helpers/layout'

import { SceneGraph } from '@open-pencil/scene-graph'
import { getNodeOrThrow } from '@open-pencil/test-support/assert'

import { computeAllLayouts, computeLayout, setTextMeasurer } from '#core/layout'

describe('layout reuse', () => {
  afterEach(() => setTextMeasurer(null))

  test('lays out again after a layer field changes without a graph write', () => {
    const graph = new SceneGraph()
    const row = autoFrame(graph, pageId(graph), {
      primaryAxisSizing: 'HUG',
      counterAxisSizing: 'HUG'
    })
    const first = rect(graph, row.id, 20, 10)
    const second = rect(graph, row.id, 20, 10)

    computeLayout(graph, row.id)
    expect(getNodeOrThrow(graph, row.id).width).toBe(40)

    getNodeOrThrow(graph, first.id).width = 50
    computeLayout(graph, row.id)

    expect(getNodeOrThrow(graph, row.id).width).toBe(70)
    expect(getNodeOrThrow(graph, second.id).x).toBe(50)
  })

  test('measures text again when the text measurer gives another size', () => {
    let width = 30
    setTextMeasurer(() => ({ width, height: 10 }))
    const graph = new SceneGraph()
    const row = autoFrame(graph, pageId(graph), {
      primaryAxisSizing: 'HUG',
      counterAxisSizing: 'HUG'
    })
    const text = graph.createNode('TEXT', row.id, {
      text: 'abc',
      textAutoResize: 'WIDTH_AND_HEIGHT',
      width: 30,
      height: 10
    })

    computeAllLayouts(graph)
    expect(getNodeOrThrow(graph, row.id).width).toBe(30)

    width = 50
    computeAllLayouts(graph)
    expect(getNodeOrThrow(graph, text.id).width).toBe(50)
    expect(getNodeOrThrow(graph, row.id).width).toBe(50)
  })
})
