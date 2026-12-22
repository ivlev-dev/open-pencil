import type { VectorNetwork } from '@open-pencil/scene-graph'
import { BLACK } from '@open-pencil/scene-graph/constants'

import type { IconPath } from './types'

/** A path filled in the icon's color, as a glyph from a symbol font draws. */
export function tintedIconPath(vectorNetwork: VectorNetwork, opacity = 1): IconPath {
  return {
    vectorNetwork,
    fills: [{ type: 'SOLID', color: BLACK, opacity, visible: true }],
    strokes: [],
    tint: ['fill']
  }
}
