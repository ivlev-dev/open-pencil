import type { Rect } from '@open-pencil/scene-graph/primitives'

/** Marks UI that floats over the canvas, such as the toolbar, for overlays to keep clear of. */
const CANVAS_OBSTACLE_ATTRIBUTE = 'data-canvas-obstacle'
const OBSTACLE_SELECTOR = `[${CANVAS_OBSTACLE_ATTRIBUTE}]`
/** Attributes whose change on an obstacle or one of its ancestors can move it. */
const OBSERVED_ATTRIBUTES = ['class', 'style', 'hidden', 'aria-hidden', CANVAS_OBSTACLE_ATTRIBUTE]

interface ObstacleCache {
  rects: Rect[]
  dirty: boolean
  /** Elements whose movement or resize can change the cached rectangles. */
  observed: Set<Element>
  resizeObserver: ResizeObserver | null
  mutationObserver: MutationObserver | null
  cleanup: (() => void) | null
}

const caches = new WeakMap<HTMLElement, ObstacleCache>()

function isElement(node: Node): node is Element {
  return node.nodeType === 1
}

function containsObstacle(node: Node, observed: ReadonlySet<Element>): boolean {
  if (!isElement(node)) return false
  if (node.matches(OBSTACLE_SELECTOR)) return true
  if (node.querySelector(OBSTACLE_SELECTOR)) return true
  for (const element of observed) {
    if (node.contains(element)) return true
  }
  return false
}

function isObservedOrAncestor(target: Node, observed: ReadonlySet<Element>): boolean {
  if (!isElement(target)) return false
  if (target.matches(OBSTACLE_SELECTOR)) return true
  for (const element of observed) {
    if (target === element || target.contains(element)) return true
  }
  return false
}

function createCache(canvas: HTMLElement): ObstacleCache {
  const cache: ObstacleCache = {
    rects: [],
    dirty: true,
    observed: new Set(),
    resizeObserver: null,
    mutationObserver: null,
    cleanup: null
  }

  const invalidate = () => {
    cache.dirty = true
  }

  // Observers live with the canvas. They only invalidate the cache; the next frame measures.
  if (typeof MutationObserver !== 'undefined') {
    const observer = new MutationObserver((records) => {
      if (!canvas.isConnected) {
        releaseCanvasOverlayObstacles(canvas)
        return
      }
      for (const record of records) {
        if (record.type === 'childList') {
          for (const node of record.addedNodes) {
            if (containsObstacle(node, cache.observed)) {
              invalidate()
              return
            }
          }
          for (const node of record.removedNodes) {
            if (containsObstacle(node, cache.observed)) {
              invalidate()
              return
            }
          }
        } else if (record.type === 'attributes') {
          if (isObservedOrAncestor(record.target, cache.observed)) {
            invalidate()
            return
          }
        }
      }
    })
    observer.observe(document.documentElement, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: OBSERVED_ATTRIBUTES
    })
    cache.mutationObserver = observer
  }

  if (typeof ResizeObserver !== 'undefined') {
    cache.resizeObserver = new ResizeObserver(invalidate)
  }

  window.addEventListener('resize', invalidate, { passive: true })
  window.addEventListener('orientationchange', invalidate, { passive: true })
  document.addEventListener('scroll', invalidate, { capture: true, passive: true })
  document.addEventListener('transitionend', invalidate, { capture: true, passive: true })
  document.addEventListener('animationend', invalidate, { capture: true, passive: true })
  cache.cleanup = () => {
    window.removeEventListener('resize', invalidate)
    window.removeEventListener('orientationchange', invalidate)
    document.removeEventListener('scroll', invalidate, true)
    document.removeEventListener('transitionend', invalidate, true)
    document.removeEventListener('animationend', invalidate, true)
  }
  return cache
}

function updateObserved(cache: ObstacleCache, canvas: HTMLElement, elements: readonly Element[]) {
  const next = new Set<Element>([canvas])
  if (canvas.parentElement) next.add(canvas.parentElement)
  for (const element of elements) next.add(element)
  if (
    next.size === cache.observed.size &&
    [...next].every((element) => cache.observed.has(element))
  ) {
    return
  }
  const observer = cache.resizeObserver
  if (observer) {
    for (const element of cache.observed) {
      if (!next.has(element)) observer.unobserve(element)
    }
    for (const element of next) {
      if (!cache.observed.has(element)) observer.observe(element)
    }
  }
  cache.observed = next
}

function measure(canvas: HTMLElement, cache: ObstacleCache): Rect[] {
  cache.dirty = false
  if (typeof document === 'undefined') {
    cache.rects = []
    return cache.rects
  }
  const box = canvas.getBoundingClientRect()
  const elements = [...document.querySelectorAll(OBSTACLE_SELECTOR)]
  const rects: Rect[] = []
  for (const element of elements) {
    const rect = element.getBoundingClientRect()
    if (rect.width === 0 || rect.height === 0) continue
    rects.push({
      x: rect.left - box.left,
      y: rect.top - box.top,
      width: rect.width,
      height: rect.height
    })
  }
  updateObserved(cache, canvas, elements)
  cache.rects = rects
  return rects
}

/**
 * Floating UI over the canvas as rectangles in the canvas's CSS pixels. Measured when the layout
 * changes and cached otherwise, so drawing a frame never forces a layout or walks the document.
 */
export function canvasOverlayObstacles(canvas: HTMLElement | null): Rect[] {
  if (!canvas || typeof document === 'undefined') return []
  let cache = caches.get(canvas)
  if (!cache) {
    cache = createCache(canvas)
    caches.set(canvas, cache)
  }
  return cache.dirty ? measure(canvas, cache) : cache.rects
}

/** Drops the cached rectangles now, as when a test changes the DOM synchronously. */
export function invalidateCanvasOverlayObstacles(canvas: HTMLElement | null): void {
  if (!canvas) return
  const cache = caches.get(canvas)
  if (cache) cache.dirty = true
}

/** Stops observing for a canvas that leaves the document; its next call measures again. */
export function releaseCanvasOverlayObstacles(canvas: HTMLElement | null): void {
  if (!canvas) return
  const cache = caches.get(canvas)
  if (!cache) return
  cache.resizeObserver?.disconnect()
  cache.mutationObserver?.disconnect()
  cache.cleanup?.()
  caches.delete(canvas)
}
