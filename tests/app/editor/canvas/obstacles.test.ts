import { afterAll, afterEach, beforeAll, describe, expect, test } from 'bun:test'

import { Window } from 'happy-dom'

import { asDouble } from '@open-pencil/test-support/doubles'

import {
  canvasOverlayObstacles,
  invalidateCanvasOverlayObstacles,
  releaseCanvasOverlayObstacles
} from '@/app/editor/canvas/obstacles'

const DOM_GLOBALS = ['window', 'document', 'MutationObserver'] as const
const saved = new Map<string, PropertyDescriptor | undefined>()
let dom: Window
const canvases: Array<{ remove(): void }> = []

interface Box {
  left: number
  top: number
  width: number
  height: number
}

beforeAll(() => {
  dom = new Window()
  for (const name of DOM_GLOBALS) {
    saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name))
    Object.defineProperty(globalThis, name, {
      configurable: true,
      writable: true,
      value: name === 'document' ? dom.document : Reflect.get(dom, name)
    })
  }
})

afterEach(() => {
  for (const canvas of canvases.splice(0)) {
    releaseCanvasOverlayObstacles(asDouble<HTMLElement>(canvas))
    canvas.remove()
  }
  dom.document.body.innerHTML = ''
})

afterAll(async () => {
  for (const [name, descriptor] of saved) {
    if (descriptor) Object.defineProperty(globalThis, name, descriptor)
    else Reflect.deleteProperty(globalThis, name)
  }
  await dom.happyDOM.close()
})

function place<T extends object>(element: T, rect: Box) {
  Object.assign(element, {
    getBoundingClientRect: () => {
      const { left, top, width, height } = rect
      return {
        left,
        top,
        right: left + width,
        bottom: top + height,
        width,
        height,
        x: left,
        y: top,
        toJSON: () => rect
      }
    }
  })
  return element
}

function addObstacle(rect: Box) {
  const element = place(dom.document.createElement('div'), rect)
  element.setAttribute('data-canvas-obstacle', '')
  dom.document.body.appendChild(element)
  return element
}

function addCanvas(rect: Box) {
  const canvas = place(dom.document.createElement('canvas'), rect)
  dom.document.body.appendChild(canvas)
  canvases.push(canvas)
  return canvas
}

function obstaclesOf(canvas: object) {
  return canvasOverlayObstacles(asDouble<HTMLElement>(canvas))
}

function tick() {
  return new Promise<void>((resolve) => {
    setTimeout(resolve, 0)
  })
}

describe('canvas overlay obstacles', () => {
  test('measures rectangles relative to the canvas once and caches until invalidated', () => {
    const canvas = addCanvas({ left: 100, top: 50, width: 800, height: 600 })
    const toolbarRect = { left: 300, top: 650, width: 240, height: 48 }
    const toolbar = addObstacle(toolbarRect)
    addObstacle({ left: 0, top: 0, width: 0, height: 0 })

    let rectReads = 0
    const original = toolbar.getBoundingClientRect.bind(toolbar)
    toolbar.getBoundingClientRect = () => {
      rectReads++
      return original()
    }

    const first = obstaclesOf(canvas)
    expect(first).toEqual([{ x: 200, y: 600, width: 240, height: 48 }])
    expect(rectReads).toBe(1)

    const second = obstaclesOf(canvas)
    expect(second).toBe(first)
    expect(rectReads).toBe(1)

    toolbarRect.left = 320
    invalidateCanvasOverlayObstacles(asDouble<HTMLElement>(canvas))
    const third = obstaclesOf(canvas)
    expect(third).toEqual([{ x: 220, y: 600, width: 240, height: 48 }])
    expect(rectReads).toBe(2)
  })

  test('remembers each canvas box and stops reading when obstacles are removed', () => {
    const first = addCanvas({ left: 0, top: 0, width: 800, height: 600 })
    const second = addCanvas({ left: 40, top: 20, width: 760, height: 580 })
    const obstacle = addObstacle({ left: 100, top: 100, width: 50, height: 30 })

    expect(obstaclesOf(first)).toEqual([{ x: 100, y: 100, width: 50, height: 30 }])
    expect(obstaclesOf(second)).toEqual([{ x: 60, y: 80, width: 50, height: 30 }])

    obstacle.remove()
    invalidateCanvasOverlayObstacles(asDouble<HTMLElement>(second))
    expect(obstaclesOf(second)).toEqual([])
  })

  test('invalidates when the document changes an obstacle attribute or inserts one', async () => {
    const canvas = addCanvas({ left: 0, top: 0, width: 800, height: 600 })
    const obstacle = addObstacle({ left: 10, top: 10, width: 20, height: 20 })
    expect(obstaclesOf(canvas)).toHaveLength(1)

    obstacle.setAttribute('style', 'display: none')
    await tick()
    place(obstacle, { left: 10, top: 10, width: 0, height: 0 })
    expect(obstaclesOf(canvas)).toEqual([])

    const added = addObstacle({ left: 50, top: 60, width: 30, height: 40 })
    await tick()
    expect(obstaclesOf(canvas)).toContainEqual({
      x: 50,
      y: 60,
      width: 30,
      height: 40
    })
    added.remove()
  })
})
