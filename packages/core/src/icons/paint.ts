import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import {
  iconTintColor,
  readIcon,
  readIconTint,
  retintIconPath,
  withIcon,
  withIconTint
} from '@open-pencil/scene-graph/icons'
import type { Color } from '@open-pencil/scene-graph/primitives'

/**
 * Makes an icon plain artwork: its frame forgets the icon and its paths their tint, so it is
 * no longer swapped, recolored as one, or exported as `<Icon>`. The paths stay as drawn.
 */
export function detachIcon(graph: SceneGraph, frameId: string): void {
  const frame = graph.getNode(frameId)
  if (!frame || !readIcon(frame)) return
  graph.updateNode(frameId, { pluginData: withIcon(frame, null) })
  for (const path of graph.getChildren(frameId))
    if (readIconTint(path).length > 0)
      graph.updateNode(path.id, { pluginData: withIconTint(path, []) })
}

/** The color an icon's tinted paths have, or null when none takes the icon's color. */
export function iconColor(graph: SceneGraph, frame: SceneNode): Color | null {
  return iconTintColor(graph.getChildren(frame.id))
}

/** Sets the color of an icon's tinted paints; paths with colors of their own keep them. */
export function recolorIcon(graph: SceneGraph, frameId: string, color: Color): void {
  for (const path of graph.getChildren(frameId))
    if (readIconTint(path).length > 0) graph.updateNode(path.id, retintIconPath(path, color))
}
