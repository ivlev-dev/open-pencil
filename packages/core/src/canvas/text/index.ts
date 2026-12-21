import type { SceneNode } from '@open-pencil/scene-graph'
import type { VisualBounds } from '@open-pencil/scene-graph/geometry'
import { textVerticalOffset } from '@open-pencil/scene-graph/text'

import { fontManager } from '#core/text/font/manager'

import { drawTextLayout } from './draw/decorations'
import { textInkBounds } from './ink-bounds'
import { buildParagraph } from './layout/build'
import { resolveParagraphLayoutWidth } from './paragraph'
import type { TextRenderer } from './renderer'

export { buildParagraph } from './layout/build'
export type { TextLayout } from './layout'
export type { ParagraphBuildOptions } from './paint'
export { textFontFeatures, textFontVariations } from './paragraph'
export { withTextParagraph } from './preparation'

import { isNodeFontLoaded, nodeFontReadiness, textBoxKey } from './readiness'

export { isNodeFontLoaded, nodeFontReadiness } from './readiness'
export type { NodeFontReadiness } from './readiness'

export function measureTextNode(
  r: TextRenderer,
  node: SceneNode,
  maxWidth?: number
): { width: number; height: number } | null {
  if (!r.fontsLoaded || !r.fontProvider || !isNodeFontLoaded(r, node)) return null
  return measureTextAsDrawn(r, node, maxWidth)
}

/**
 * `node`'s size in the fonts the canvas draws it with now, ready or not: what a text being typed
 * shows, which its edit draws from the same fonts.
 */
export function measureTextAsDrawn(
  r: TextRenderer,
  node: SceneNode,
  maxWidth?: number
): { width: number; height: number } | null {
  if (!r.fontsLoaded || !r.fontProvider) return null
  if (node.type !== 'TEXT' || !node.text) return null

  const layoutWidth = resolveParagraphLayoutWidth(node, maxWidth)
  const measure = () => {
    const paragraph = buildParagraph(r, node)
    paragraph.layout(layoutWidth)
    const width = paragraph.getLongestLine()
    const height = paragraph.getHeight()
    paragraph.delete()
    return { width: Math.ceil(width), height: Math.ceil(height) }
  }
  // Layout asks for the same text at the same width many times per pass.
  return r.textPreparationCache
    ? r.textPreparationCache.measure(
        node,
        layoutWidth,
        fontManager.generation(),
        r.fontProvider,
        measure
      )
    : measure()
}

/**
 * How far down `node`'s box its first line's baseline is drawn, which aligns it by baseline in an
 * auto layout row; `undefined` while its fonts are not ready, or for empty text.
 */
export function measureTextBaseline(r: TextRenderer, node: SceneNode): number | undefined {
  if (!r.fontsLoaded || !r.fontProvider || !isNodeFontLoaded(r, node)) return undefined
  if (node.type !== 'TEXT' || !node.text) return undefined
  const compute = () => {
    const layout = buildParagraph(r, node)
    try {
      const first = layout.getLineMetrics().at(0)
      return first ? first.baseline + textVerticalOffset(node, layout.getHeight()) : undefined
    } finally {
      layout.delete()
    }
  }
  return r.textPreparationCache
    ? r.textPreparationCache.baseline(
        node,
        textBoxKey(node),
        fontManager.generation(),
        r.fontProvider,
        compute
      )
    : compute()
}

export function buildTextPicture(r: TextRenderer, node: SceneNode): Uint8Array | null {
  if (!r.fontsLoaded || !r.fontProvider || !isNodeFontLoaded(r, node)) return null
  if (node.type !== 'TEXT' || !node.text) return null

  const ck = r.ck
  const recorder = new ck.PictureRecorder()
  const bounds = ck.LTRBRect(0, 0, node.width || 1e6, node.height || 1e6)
  const recCanvas = recorder.beginRecording(bounds)

  const layout = buildParagraph(r, node)
  const paint = new ck.Paint()
  try {
    drawTextLayout(
      ck,
      recCanvas,
      node,
      { paragraph: layout },
      0,
      paint,
      r.documentColorSpace ?? 'srgb'
    )
  } finally {
    paint.delete()
    layout.delete()
  }

  const picture = recorder.finishRecordingAsPicture()
  recorder.delete()

  const bytes = picture.serialize()
  picture.delete()
  return bytes ?? null
}

/**
 * Where `node`'s glyphs draw ink in its box (`textInkBounds`), measured once per shaping, box,
 * and alignment; `undefined` while its fonts are not ready or for text set on a path.
 */
export function measureTextInkAsDrawn(
  r: TextRenderer,
  node: SceneNode
): VisualBounds | null | undefined {
  if (!r.fontsLoaded || !r.fontProvider) return undefined
  if (node.type !== 'TEXT' || node.textPathData) return undefined
  const readiness = nodeFontReadiness(r, node)
  if (readiness === 'pending' || readiness === 'exhausted') return undefined
  if (!node.text) return null
  const compute = () => {
    const layout = buildParagraph(r, node, undefined, { halfLeading: true })
    try {
      return textInkBounds(node, layout, textVerticalOffset(node, layout.getHeight()))
    } finally {
      layout.delete()
    }
  }
  const key = textBoxKey(node)
  return r.textPreparationCache
    ? r.textPreparationCache.ink(node, key, fontManager.generation(), r.fontProvider, compute)
    : compute()
}
