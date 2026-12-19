import { afterEach, expect, test } from 'bun:test'

import { createEditor, type Editor } from '@open-pencil/core'

let editor: Editor

afterEach(() => editor.dispose())

function trackRepaint() {
  editor = createEditor()
  const repaints: string[] = []
  const overlayEvents: number[] = []
  editor.onEditorEvent('repaint:requested', ({ layer }) => repaints.push(layer))
  editor.onEditorEvent('overlays:animated', () => overlayEvents.push(1))
  return { repaints, overlayEvents, renderVersion: () => editor.state.renderVersion }
}

test('hover and other overlay-only state repaint the overlay layer, not the scene', () => {
  const { repaints, overlayEvents, renderVersion } = trackRepaint()
  const version = renderVersion()
  editor.setHoveredNode('layer-1')
  editor.setAutoLayoutHover({ nodeId: 'layer-1', kind: 'padding', side: 'top' })
  editor.setShapeHandleHover({
    nodeId: 'layer-1',
    single: false,
    handle: 'topLeft',
    label: 'Top left',
    pointer: { x: 0, y: 0 }
  })
  editor.setMeasurementMode('shallow')
  editor.setMarquee({ x: 0, y: 0, width: 10, height: 10 })
  editor.setDropTarget('layer-1')
  editor.setRenamingLabel('layer-1')
  editor.setCodeFocusNode('layer-1')

  expect(repaints).toEqual([])
  expect(overlayEvents.length).toBeGreaterThan(0)
  expect(renderVersion()).toBe(version)
})

test('rotation preview still repaints the scene', () => {
  const { repaints, renderVersion } = trackRepaint()
  const version = renderVersion()
  editor.setRotationPreview({ nodeId: 'layer-1', angle: 15 })
  expect(repaints).toEqual(['full'])
  expect(renderVersion()).toBeGreaterThan(version)
})
