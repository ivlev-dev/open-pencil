import { convertFills, fillToKiwiPaint } from '@open-pencil/fig/node-change'
import type { Fill, SceneNode } from '@open-pencil/scene-graph'
import { copyFills } from '@open-pencil/scene-graph/copy'

import { fallbackPageBackground } from './shared'

/** Every background paint a page stores, converted from its raw Figma records. */
export function getPageBackgrounds(page: SceneNode): readonly Fill[] {
  const rawPaints = page.source.fig.rawNodeFields.backgroundPaints
  const fills = Array.isArray(rawPaints)
    ? convertFills(rawPaints as Parameters<typeof convertFills>[0])
    : fallbackPageBackground(page)
  return Object.freeze(copyFills(fills))
}

/**
 * `page`'s source data storing `backgrounds` as its background paints, whatever paints they are,
 * for a write that keeps what the page already holds, such as converting its colors.
 */
export function pageSourceWithBackgrounds(
  page: SceneNode,
  backgrounds: readonly Fill[]
): SceneNode['source'] {
  const rawNodeFields = structuredClone(page.source.fig.rawNodeFields)
  rawNodeFields.backgroundPaints = backgrounds.map((fill) => fillToKiwiPaint(fill))
  if (backgrounds[0]) rawNodeFields.backgroundColor = structuredClone(backgrounds[0].color)
  return {
    ...structuredClone(page.source),
    fig: { ...structuredClone(page.source.fig), rawNodeFields }
  }
}
