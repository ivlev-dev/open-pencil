import { expect, spyOn, test } from 'bun:test'

import { effect } from '#core-tests/canvas/blur/helpers'

import { SceneGraph, type Effect } from '@open-pencil/scene-graph'
import { expectDefined } from '@open-pencil/test-support/assert'

import { SkiaRenderer } from '#core/canvas'
import { getCanvasKit } from '#core/canvaskit'

const ck = await getCanvasKit()

function rendererWithFailingRect(effects: Effect[]) {
  const renderer = new SkiaRenderer(ck, expectDefined(ck.MakeSurface(40, 40), 'surface'))
  const graph = new SceneGraph()
  const page = graph.getPages()[0]
  graph.createNode('RECTANGLE', page.id, { width: 20, height: 20, effects })
  renderer.pageId = page.id
  renderer.viewportWidth = 40
  renderer.viewportHeight = 40
  const shapes = spyOn(renderer, 'renderShape').mockImplementation(() => {
    throw new Error('draw failed')
  })
  const render = () => renderer.render(graph, new Set(), {}, 1)
  const dispose = () => {
    shapes.mockRestore()
    renderer.destroy()
  }
  return { renderer, render, dispose }
}

test('a frame whose scene draw throws closes the saves it opened on the screen canvas', () => {
  const { renderer, render, dispose } = rendererWithFailingRect([])
  const canvas = renderer.surface.getCanvas()
  const entrySaves = canvas.getSaveCount()
  try {
    expect(render).toThrow('draw failed')
    expect(canvas.getSaveCount()).toBe(entrySaves)
  } finally {
    dispose()
  }
})

test('a layer-blurred node whose draw throws leaves the effect layer paint without a filter', () => {
  const { renderer, render, dispose } = rendererWithFailingRect([effect('LAYER_BLUR', 4)])
  const imageFilters = spyOn(renderer.effectLayerPaint, 'setImageFilter')
  try {
    expect(render).toThrow('draw failed')
    expect(imageFilters).toHaveBeenCalled()
    expect(imageFilters.mock.calls.at(-1)).toEqual([null])
  } finally {
    imageFilters.mockRestore()
    dispose()
  }
})

test('an overlay frame with unchanged inputs skips clearing, drawing, and flushing', () => {
  const surface = expectDefined(ck.MakeSurface(64, 64), 'surface')
  const renderer = new SkiaRenderer(ck, surface)
  const graph = new SceneGraph()
  const page = expectDefined(graph.getPages()[0], 'page')
  const frame = graph.createNode('FRAME', page.id, { name: 'Frame', width: 40, height: 30 })
  renderer.pageId = page.id
  renderer.viewportWidth = 64
  renderer.viewportHeight = 64
  renderer.showRulers = false
  const flush = spyOn(renderer.surface, 'flush')
  try {
    const renderOverlay = (selected: Set<string>, hovered: string | null) =>
      renderer.render(
        graph,
        selected,
        { hoveredNodeId: hovered, showPixelGrid: false },
        1,
        'overlays'
      )

    renderOverlay(new Set(), null)
    expect(flush).toHaveBeenCalledTimes(1)

    // Nothing moved: the transparent overlay keeps what it drew last time.
    renderOverlay(new Set(), null)
    expect(flush).toHaveBeenCalledTimes(1)

    // Hover and selection are part of what the overlay draws.
    renderOverlay(new Set(), frame.id)
    expect(flush).toHaveBeenCalledTimes(2)
    renderOverlay(new Set([frame.id]), frame.id)
    expect(flush).toHaveBeenCalledTimes(3)

    // An animated pulse redraws the same inputs and leaves the next frame to draw once more.
    renderer.aiMarkActive([frame.id])
    renderOverlay(new Set([frame.id]), frame.id)
    expect(flush).toHaveBeenCalledTimes(4)
    renderer.aiClearActive([frame.id])
    renderOverlay(new Set([frame.id]), frame.id)
    expect(flush).toHaveBeenCalledTimes(5)
    renderOverlay(new Set([frame.id]), frame.id)
    expect(flush).toHaveBeenCalledTimes(5)
  } finally {
    flush.mockRestore()
    renderer.destroy()
  }
})
