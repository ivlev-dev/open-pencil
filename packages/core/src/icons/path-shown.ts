import type { IconPathInfo } from './types'

/** Whether an SVG path element and its ancestors are all visible. */
export function isSVGPathShown(path: Pick<IconPathInfo, 'elements'>): boolean {
  return path.elements.every((element) => element.visible)
}
