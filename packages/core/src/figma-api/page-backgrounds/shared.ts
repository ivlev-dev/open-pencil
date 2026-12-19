import type { Fill, SceneNode } from '@open-pencil/scene-graph'
import type { Color } from '@open-pencil/scene-graph/primitives'

import { CANVAS_BG_COLOR } from '#core/constants'

/** Whether a stored value has every color channel as a number. */
export function isColor(value: unknown): value is Color {
  if (!value || typeof value !== 'object') return false
  const color = value as Partial<Color>
  return (
    typeof color.r === 'number' &&
    typeof color.g === 'number' &&
    typeof color.b === 'number' &&
    typeof color.a === 'number'
  )
}

/** A page's background when it stores no raw paint: its backgroundColor or the default. */
export function fallbackPageBackground(page: SceneNode): Fill[] {
  const rawColor = page.source.fig.rawNodeFields.backgroundColor
  const color = isColor(rawColor) ? structuredClone(rawColor) : { ...CANVAS_BG_COLOR }
  return [{ type: 'SOLID', color, opacity: 1, visible: true, blendMode: 'NORMAL' }]
}
