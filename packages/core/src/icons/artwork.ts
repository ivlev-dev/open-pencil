import { iconToSVG, type IconifyIcon } from '@iconify/utils'

import type { Rect, Size } from '@open-pencil/scene-graph/primitives'

import { extractSVGContent, type SVGContent } from '#core/icons/svg'
import { vectorizeSVGContent } from '#core/vector/vectorize/svg/to-vectors'
import {
  resolveSVGViewportMapping,
  type SVGViewportAttributes
} from '#core/vector/vectorize/svg/transform'

import { isSVGPathShown } from './path-shown'
export { tintedIconPath } from './tint'
import type { IconData, IconPath } from './types'

/**
 * The paths SVG content draws in a `box`, its viewBox `space` mapped there as the outermost
 * `<svg>` says: the paths and paints SVG import makes, without its layers and text.
 */
export function svgIconPaths(
  content: SVGContent,
  space: Rect,
  box: Size,
  attributes: SVGViewportAttributes = {}
): IconPath[] {
  const viewport = resolveSVGViewportMapping(space, box, attributes)
  return vectorizeSVGContent({ ...content, texts: [] }, viewport)
    .paths.filter(isSVGPathShown)
    .map(({ vectorNetwork, fills, strokes, tint }) => ({ vectorNetwork, fills, strokes, tint }))
}

/**
 * An Iconify icon at `size`. Iconify's own rendering applies its box, defaulting to 16, and any
 * turn or flip, before the shapes are placed in the icon box as SVG import places them.
 */
export function buildIconData(
  icon: IconifyIcon,
  prefix: string,
  iconName: string,
  size: number
): IconData {
  const rendered = iconToSVG(icon)
  const [x, y, width, height] = rendered.viewBox
  return {
    prefix,
    name: iconName,
    width: size,
    height: size,
    paths: svgIconPaths(
      extractSVGContent(rendered.body),
      { x, y, width, height },
      { width: size, height: size }
    )
  }
}
