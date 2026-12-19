import type { Fill, SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { normalizeColor } from '@open-pencil/scene-graph/color'
import type { Color } from '@open-pencil/scene-graph/primitives'

import { CANVAS_BG_COLOR, PAGE_DEFAULT_BACKGROUNDS, type InterfaceTheme } from '#core/constants'

import { isColor } from './page-backgrounds/shared'

function rawSolidColor(value: unknown): Color {
  if (!value || typeof value !== 'object') return { ...CANVAS_BG_COLOR }
  const color = value as Partial<Color>
  return normalizeColor({
    r: typeof color.r === 'number' ? color.r : 0,
    g: typeof color.g === 'number' ? color.g : 0,
    b: typeof color.b === 'number' ? color.b : 0,
    a: typeof color.a === 'number' ? color.a : 1
  })
}

interface RawBackgroundPaint {
  type?: unknown
  color?: unknown
  opacity?: unknown
  visible?: unknown
}

/**
 * Project the supported visible solid page paint into editor view state. Reads the stored Figma
 * raw paint without loading the Fig export runtime, as the editor does on every document open.
 */
export function getPageColor(page: SceneNode | undefined): Color {
  if (!page) return { ...CANVAS_BG_COLOR }
  const raw = page.source.fig.rawNodeFields
  const paints = raw.backgroundPaints
  if (Array.isArray(paints)) {
    const paint = (paints as Array<RawBackgroundPaint | null | undefined>).find(
      (entry) =>
        entry && typeof entry === 'object' && entry.type === 'SOLID' && entry.visible !== false
    )
    if (!paint) return { ...CANVAS_BG_COLOR }
    const color = rawSolidColor(paint.color)
    const opacity = typeof paint.opacity === 'number' ? paint.opacity : 1
    return { ...color, a: color.a * opacity }
  }
  const color = raw.backgroundColor
  return isColor(color) ? { ...color } : { ...CANVAS_BG_COLOR }
}

/** Whether a page stores a background of its own, as one opened from a file does. */
export function hasStoredBackground(page: SceneNode): boolean {
  const { backgroundPaints, backgroundColor } = page.source.fig.rawNodeFields
  return backgroundPaints !== undefined || backgroundColor !== undefined
}

/** Gives a new page Figma's background for the interface theme it is made in. */
export function setDefaultPageBackground(
  graph: SceneGraph,
  page: SceneNode,
  theme: InterfaceTheme = 'light'
): void {
  const color = { ...PAGE_DEFAULT_BACKGROUNDS[theme] }
  setPageBackgrounds(graph, page, [
    { type: 'SOLID', color, opacity: 1, visible: true, blendMode: 'NORMAL' }
  ])
}

/**
 * Stores `backgrounds` as the page's raw paints. Page backgrounds are at most one solid paint,
 * whose raw record is written here without loading the Fig export runtime.
 */
export function setPageBackgrounds(
  graph: SceneGraph,
  page: SceneNode,
  backgrounds: readonly Fill[]
): void {
  if (page.type !== 'CANVAS') throw new Error('backgrounds is only supported on pages')
  if (backgrounds.length > 1 || backgrounds.some((paint) => paint.type !== 'SOLID')) {
    throw new Error('Page backgrounds currently support at most one solid paint')
  }
  const rawNodeFields = structuredClone(page.source.fig.rawNodeFields)
  rawNodeFields.backgroundPaints = backgrounds.map((fill) => ({
    type: fill.type,
    opacity: fill.opacity,
    visible: fill.visible,
    blendMode: fill.blendMode ?? 'NORMAL',
    color: { ...fill.color, a: 'a' in fill.color ? fill.color.a : 1 }
  }))
  if (backgrounds[0]) rawNodeFields.backgroundColor = structuredClone(backgrounds[0].color)
  const source: SceneNode['source'] = {
    ...structuredClone(page.source),
    fig: { ...structuredClone(page.source.fig), rawNodeFields }
  }
  graph.updateNode(page.id, { source })
}
