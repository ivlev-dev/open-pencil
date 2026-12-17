import type { NodeChange } from '@open-pencil/kiwi/fig/codec'
import type { SceneNode } from '@open-pencil/scene-graph'
import {
  hasPluginData,
  OPEN_PENCIL_PLUGIN_DATA,
  withPluginData
} from '@open-pencil/scene-graph/plugin-data'
import {
  FIGMA_STATUS_STATE_IDS,
  figmaDevStatusOf,
  type FigmaDevStatus
} from '@open-pencil/scene-graph/statuses'

import { readEffectiveFigmaRawField } from '../source-metadata'
import type { KiwiNodeChange } from './export/context'
import { readNodeChangePluginData } from './plugin-data'

const FIGMA_SECTION_STATUS = { READY_FOR_DEV: 'BUILD', COMPLETED: 'COMPLETED' } as const

function figmaStatus(nc: NodeChange): FigmaDevStatus | null {
  const info: unknown = nc.sectionStatusInfo
  // Figma keeps only Ready for dev or Completed in `sectionStatusInfo`; anything else is none.
  if (info === null || typeof info !== 'object' || Array.isArray(info)) return null
  const status: unknown = Reflect.get(info, 'status')
  if (status === 'BUILD') return 'READY_FOR_DEV'
  if (status === 'COMPLETED') return 'COMPLETED'
  return null
}

/**
 * A record's status. Figma keeps only Ready for dev or Completed in `sectionStatusInfo`;
 * OpenPencil's plugin data names any state. The plugin data counts while Figma's field still
 * agrees with it; once someone changed the status in Figma, Figma's status counts.
 */
export function extractNodeStatus(nc: NodeChange): string | null {
  const figma = figmaStatus(nc)
  const stored = readNodeChangePluginData(nc, OPEN_PENCIL_PLUGIN_DATA.status) ?? null
  if (stored !== null && figmaDevStatusOf(stored) === figma) return stored
  return figma ? FIGMA_STATUS_STATE_IDS[figma] : null
}

/**
 * Writes the status as Figma reads it, where it has a counterpart, and as plugin data. A status
 * unchanged since the file was read keeps the file's own record.
 */
export function serializeNodeStatus(node: SceneNode, nc: KiwiNodeChange): void {
  if (node.status != null || hasPluginData(node.pluginData, OPEN_PENCIL_PLUGIN_DATA.status))
    node.pluginData = withPluginData(
      node.pluginData,
      OPEN_PENCIL_PLUGIN_DATA.status,
      node.status ?? undefined
    )
  if (readEffectiveFigmaRawField(node, 'sectionStatusInfo') !== undefined) return
  const figma = node.status ? figmaDevStatusOf(node.status) : null
  if (figma) nc.sectionStatusInfo = { status: FIGMA_SECTION_STATUS[figma] }
}
