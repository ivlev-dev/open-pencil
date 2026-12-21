import type { Editor } from '@open-pencil/core'
import { sampleScenePixels } from '@open-pencil/core/editor/eyedropper'
import type { ScenePixels } from '@open-pencil/core/editor/eyedropper'

/** The screen pixels around a world point at the view's zoom, the centre one sampled. */
export function sampleEyedropperPixels(
  editor: Editor,
  cx: number,
  cy: number,
  size: number
): ScenePixels | null {
  const renderer = editor.renderer
  if (!renderer) return null
  const { currentPageId, zoom } = editor.state
  return sampleScenePixels(renderer.ck, renderer, editor.graph, currentPageId, cx, cy, size, zoom)
}
