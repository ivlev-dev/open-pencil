import { onScopeDispose, shallowRef, type ShallowRef } from 'vue'

import type { Editor } from '@open-pencil/core'
import { renderNodesToImageAsync } from '@open-pencil/core/io/formats/raster'

/** The pixels a filmstrip picture is across: twice its width in a wide panel. */
const FILMSTRIP_WIDTH = 480
/** How long a slide rests after a change before its picture is drawn again. */
const REST_MS = 250

/**
 * Pictures of a deck's slides, `width` pixels across, each drawn again once the slide it shows
 * rests after a change.
 */
export function useSlideThumbnails(
  editor: Editor,
  { width = FILMSTRIP_WIDTH }: { width?: number } = {}
): {
  urls: ShallowRef<ReadonlyMap<string, string>>
  want: (id: string, wanted: boolean) => void
} {
  const urls = shallowRef<ReadonlyMap<string, string>>(new Map())
  const wanted = new Set<string>()
  const stale = new Set<string>()
  /** Counts each slide's changes, so a picture drawn from an older state is dropped. */
  const revisions = new Map<string, number>()
  let resetGeneration = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  let disposed = false
  let drawing = false

  function revisionOf(id: string): number {
    return revisions.get(id) ?? 0
  }

  function isDisposed(): boolean {
    return disposed
  }

  function touched(id: string): void {
    revisions.set(id, revisionOf(id) + 1)
  }

  function setURL(id: string, url: string | null): void {
    const next = new Map(urls.value)
    const previous = next.get(id)
    if (previous) URL.revokeObjectURL(previous)
    if (url) next.set(id, url)
    else next.delete(id)
    urls.value = next
  }

  function schedule(delay: number): void {
    clearTimeout(timer)
    timer = setTimeout(() => {
      timer = undefined
      void drawNext()
    }, delay)
  }

  /** One slide a turn, so drawing a long deck never holds the page up. */
  async function drawNext(): Promise<void> {
    if (disposed || drawing) return
    const id = [...stale].find((slide) => wanted.has(slide))
    if (id === undefined) return
    const { renderer, graph } = editor
    if (!renderer) {
      schedule(REST_MS)
      return
    }
    // A canvas that just opened, such as the presentation's, draws text only once its fonts load.
    if (!renderer.fontsLoaded) {
      void renderer.whenFontsLoaded().then(() => {
        if (!disposed) schedule(0)
        return undefined
      })
      return
    }
    stale.delete(id)
    const slide = graph.getNode(id)
    const pageId = graph.pageOf(id)
    if (slide && pageId && slide.width > 0) {
      const generation = resetGeneration
      const revision = revisionOf(id)
      drawing = true
      let image: Uint8Array<ArrayBuffer> | null = null
      try {
        image = await renderNodesToImageAsync(renderer.ck, renderer, graph, pageId, [id], {
          scale: width / slide.width,
          format: 'PNG',
          useAbsoluteBounds: true
        })
      } catch (error) {
        console.warn('[Slides] Could not draw a slide thumbnail', error)
      } finally {
        drawing = false
      }
      const stillCurrent =
        !isDisposed() &&
        generation === resetGeneration &&
        revision === revisionOf(id) &&
        graph.getNode(id) !== undefined
      if (stillCurrent) {
        setURL(id, image ? URL.createObjectURL(new Blob([image], { type: 'image/png' })) : null)
      }
    }
    if (!isDisposed() && timer === undefined) schedule(0)
  }

  function markStale(id: string): void {
    const slide = editor.graph.closest(id, (node) => node.type === 'SLIDE')
    if (slide) {
      touched(slide.id)
      stale.add(slide.id)
      schedule(REST_MS)
    }
  }

  function reset(): void {
    resetGeneration++
    for (const url of urls.value.values()) URL.revokeObjectURL(url)
    urls.value = new Map()
    for (const id of wanted) {
      touched(id)
      stale.add(id)
    }
    schedule(0)
  }

  const stops = [
    editor.onEditorEvent('node:created', (node) => markStale(node.id)),
    editor.onEditorEvent('node:updated', markStale),
    editor.onEditorEvent('node:reparented', (id, oldParentId) => {
      markStale(id)
      if (oldParentId) markStale(oldParentId)
    }),
    editor.onEditorEvent('node:reordered', markStale),
    editor.onEditorEvent('node:deleted', (id, parentId) => {
      touched(id)
      if (urls.value.has(id)) setURL(id, null)
      if (parentId) markStale(parentId)
    }),
    editor.onEditorEvent('font:loaded', reset),
    editor.onEditorEvent('graph:replaced', reset)
  ]

  onScopeDispose(() => {
    disposed = true
    clearTimeout(timer)
    for (const stop of stops) stop()
    for (const url of urls.value.values()) URL.revokeObjectURL(url)
  })

  return {
    urls,
    want(id, isWanted) {
      if (!isWanted) wanted.delete(id)
      else if (!wanted.has(id)) {
        wanted.add(id)
        if (!urls.value.has(id)) {
          touched(id)
          stale.add(id)
        }
        schedule(0)
      }
    }
  }
}
