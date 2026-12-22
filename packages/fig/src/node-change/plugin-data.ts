import { guidString } from '#fig/document/guid'
import * as v from 'valibot'

import type { NodeChange, PluginData, PluginRelaunchData } from '@open-pencil/kiwi/fig/codec'
import type {
  ExportSetting,
  PluginDataEntry,
  PluginRelaunchDataEntry,
  SceneNode,
  VectorNetwork
} from '@open-pencil/scene-graph'
import { EXPORT_COLOR_PROFILE_NAMES } from '@open-pencil/scene-graph/color'
import { compactExportSetting, type ExportFormatId } from '@open-pencil/scene-graph/export-format'
import { clampExportScale } from '@open-pencil/scene-graph/export-scale'
import {
  SHAPE_ADDRESS,
  shapeTrackData,
  shapeTrackOfData,
  type KeyframeTrack
} from '@open-pencil/scene-graph/motion'
import { sharedEmptyRecord } from '@open-pencil/scene-graph/node-defaults'
import {
  hasPluginData,
  OPEN_PENCIL_PLUGIN_DATA,
  OPEN_PENCIL_PLUGIN_ID,
  withPluginData,
  type PluginDataField
} from '@open-pencil/scene-graph/plugin-data'
import type { GUID, Rect } from '@open-pencil/scene-graph/primitives'
import { effectBindingTarget, paintBindingTarget } from '@open-pencil/scene-graph/variables'

import { readEffectiveFigmaRawField } from '../source-metadata'
import {
  consumptionEntryFields,
  resolveTextStyleConsumptionEntry,
  resolveVariableConsumptionEntry,
  variableConsumptionEntries,
  referencesVariable
} from './variable/bindings'
import { effectBindingsFromKiwi } from './variable/effects'
import { staticVariableData } from './variable/expression'

const { boundVariables, exportSettings, libraryLayer, librarySource, shapeTrack, textPathBox } =
  OPEN_PENCIL_PLUGIN_DATA

const NATIVE_EXPORT_FORMATS: Record<string, ExportFormatId> = {
  PNG: 'png',
  JPEG: 'jpg',
  SVG: 'svg',
  PDF: 'pdf',
  LOTTIE: 'lottie',
  DOTLOTTIE: 'dotlottie'
}

const entriesByArray = new WeakMap<object, Map<string, { value: string; pluginID: string }>>()

/** OpenPencil's first entry for `key` in a record's plugin data, indexed once per entry list. */
function pluginEntryFor(
  entries: NodeChange['pluginData'] | undefined,
  key: string
): { value: string; pluginID: string } | undefined {
  if (!entries?.length) return undefined
  let byKey = entriesByArray.get(entries)
  if (!byKey) {
    byKey = new Map()
    for (const entry of entries) {
      if (entry.pluginID !== OPEN_PENCIL_PLUGIN_ID) continue
      if (!byKey.has(entry.key)) byKey.set(entry.key, entry)
    }
    entriesByArray.set(entries, byKey)
  }
  return byKey.get(key)
}

/** An OpenPencil plugin-data value on a record read from a `.fig` file. */
export function readNodeChangePluginData<T>(
  nc: Pick<NodeChange, 'pluginData'>,
  field: PluginDataField<T>
): T | undefined {
  return field.decode(pluginEntryFor(nc.pluginData, field.key)?.value)
}

export function applyExportSettingsPluginData(
  node: Pick<SceneNode, 'exportSettings' | 'pluginData' | 'source'>
): void {
  if (node.exportSettings.length === 0) return
  if (
    !hasPluginData(node.pluginData, exportSettings) &&
    Array.isArray(readEffectiveFigmaRawField(node, 'exportSettings'))
  ) {
    return
  }
  node.pluginData = withPluginData(node.pluginData, exportSettings, node.exportSettings)
}

/**
 * textPathBox is OpenPencil-only state (the node-local rect the TEXT_PATH
 * layout path maps onto, after import-time box expansion and resize scaling).
 * The Kiwi schema has no home for it, and reconstructing it from an expanded,
 * resized node is ambiguous — persist it as plugin data so save/reopen keeps
 * reflow anchored correctly. A node still saved in its Figma box gets none: the
 * reader rebuilds the box from that, and this one, in the expanded node's
 * coordinates, would shift the path off the lettering a second time.
 */
export function applyTextPathBoxPluginData(
  node: {
    textPathBox: Rect | null
    pluginData: PluginDataEntry[]
  },
  savedInFigmaBox: boolean
): void {
  if (!node.textPathBox) return
  node.pluginData = withPluginData(
    node.pluginData,
    textPathBox,
    savedInFigmaBox ? undefined : node.textPathBox
  )
}

/**
 * A vector layer's shape track, which a `.fig` has no field for, kept as plugin data beside it:
 * Figma shows the layer's own path, its first shape. Each keyframe keeps its whole path, so a track
 * whose shapes no longer fit the path, as after a point was added, is kept too. An easing variable
 * is named by the ID it has in the file, as it reads back. A layer with no track keeps no entry.
 */
export function applyShapeTrackPluginData(
  node: Pick<SceneNode, 'keyframeTracks' | 'pluginData'>,
  varIdToGuid?: ReadonlyMap<string, GUID>
): void {
  const track = node.keyframeTracks[SHAPE_ADDRESS] as KeyframeTrack | undefined
  const fileId = (id: string) => {
    const guid = varIdToGuid?.get(id)
    return guid ? guidString(guid) : id
  }
  const data = track && shapeTrackData(track, fileId)
  if (data || hasPluginData(node.pluginData, shapeTrack))
    node.pluginData = withPluginData(node.pluginData, shapeTrack, data ?? undefined)
}

/** The shape track a record keeps beside its path, put on `own`, its path as read. */
export function extractShapeTrack(nc: NodeChange, own: VectorNetwork | null): KeyframeTrack | null {
  const data = readNodeChangePluginData(nc, shapeTrack)
  return data ? shapeTrackOfData(data, own) : null
}

export function extractTextPathBox(nc: NodeChange): Rect | null {
  return readNodeChangePluginData(nc, textPathBox) ?? null
}

const EMPTY_BOUND_VARIABLES: Record<string, string> = sharedEmptyRecord<string>()

/** The stored bindings, or undefined for none; an empty object decodes to none without valibot. */
function readBoundVariablesPluginData(nc: NodeChange): Record<string, string> | undefined {
  const entry = pluginEntryFor(nc.pluginData, boundVariables.key)
  if (!entry) return undefined
  const value: unknown = entry.value
  if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
    let count = 0
    for (const key in value) if (Object.hasOwn(value, key)) count++
    if (count === 0) return undefined
  }
  return boundVariables.decode(entry.value)
}

function hasEntries(record: Record<string, string>): boolean {
  for (const key in record) if (Object.hasOwn(record, key)) return true
  return false
}

interface PaintColorBinding {
  index: number
  variableId: string
}

const paintColorBindingsCache = new WeakMap<object, PaintColorBinding[] | null>()

function paintColorBindings(
  paints: NonNullable<NodeChange['fillPaints']> | undefined
): PaintColorBinding[] | null {
  if (!paints?.length) return null
  const known = paintColorBindingsCache.get(paints)
  if (known !== undefined) return known
  let bindings: PaintColorBinding[] | null = null
  for (let index = 0; index < paints.length; index++) {
    const paint = paints[index]
    if (paint.colorVar === undefined) continue
    const variableGuid = staticVariableData(paint.colorVar)?.value?.alias?.guid
    if (variableGuid) (bindings ??= []).push({ index, variableId: guidString(variableGuid) })
  }
  paintColorBindingsCache.set(paints, bindings)
  return bindings
}

function addStoredBindings(
  nc: NodeChange,
  bindings: Record<string, string>,
  stored: Record<string, string>,
  decidedByPaints: boolean
): void {
  for (const [field, variableId] of Object.entries(stored)) {
    if (decidedByPaints && decidedByBindingSource(nc, field)) continue
    bindings[field] = variableId
  }
}

function addConsumptionBindings(
  nc: NodeChange,
  bindings: Record<string, string>,
  entries: ReturnType<typeof variableConsumptionEntries>
): void {
  for (const entry of entries) {
    const binding =
      resolveVariableConsumptionEntry(entry) ??
      (nc.styleType === 'TEXT' ? resolveTextStyleConsumptionEntry(entry) : undefined)
    // A face binds by style or by weight, so the record's FONT_STYLE replaces the other one.
    if (binding) {
      for (const field of consumptionEntryFields(entry, nc.styleType === 'TEXT'))
        Reflect.deleteProperty(bindings, field)
      bindings[binding.field] = binding.variableId
    } else if (entry.variableField && !referencesVariable(entry.variableData?.dataType)) {
      for (const field of consumptionEntryFields(entry, nc.styleType === 'TEXT'))
        Reflect.deleteProperty(bindings, field)
    }
  }
}

function addPaintBindings(
  bindings: Record<string, string>,
  field: 'fills' | 'strokes',
  paintBindings: readonly PaintColorBinding[]
): void {
  for (const { index, variableId } of paintBindings)
    bindings[`${field}/${index}/color`] = variableId
}

export function extractBoundVariables(nc: NodeChange): Record<string, string> {
  const stored = readBoundVariablesPluginData(nc)
  const consumption = variableConsumptionEntries(nc)
  const hasConsumption = consumption.length > 0
  const fillPaints = nc.fillPaints
  const strokePaints = nc.strokePaints
  const fillBindings = paintColorBindings(fillPaints)
  const strokeBindings = paintColorBindings(strokePaints)
  const effects = nc.effects
  const effectBindings = effects?.length ? effectBindingsFromKiwi(effects) : undefined
  let hasEffects = false
  if (effectBindings)
    for (const key in effectBindings)
      if (Object.hasOwn(effectBindings, key)) {
        hasEffects = true
        break
      }
  if (
    (stored === undefined || !hasEntries(stored)) &&
    !hasConsumption &&
    !fillBindings &&
    !strokeBindings &&
    !hasEffects
  )
    return EMPTY_BOUND_VARIABLES
  // Each paint and effect carries its own aliases. An instance's copy pairs its component's plugin
  // data with paints or effects an override set, so the plugin data can name a binding they dropped.
  const bindings: Record<string, string> = {}
  if (stored !== undefined) {
    const decidedByPaints =
      fillPaints !== undefined || strokePaints !== undefined || effects !== undefined
    addStoredBindings(nc, bindings, stored, decidedByPaints)
  }
  if (hasConsumption) addConsumptionBindings(nc, bindings, consumption)
  if (fillBindings) addPaintBindings(bindings, 'fills', fillBindings)
  if (strokeBindings) addPaintBindings(bindings, 'strokes', strokeBindings)
  if (hasEffects && effectBindings) Object.assign(bindings, effectBindings)
  return bindings
}

function decidedByBindingSource(nc: NodeChange, field: string): boolean {
  if (effectBindingTarget(field)) return nc.effects !== undefined
  const list = paintBindingTarget(field)?.list
  return list === 'fills'
    ? nc.fillPaints !== undefined
    : list === 'strokes' && nc.strokePaints !== undefined
}

function mapNativeImageType(imageType: unknown): ExportFormatId | null {
  if (typeof imageType === 'string') return NATIVE_EXPORT_FORMATS[imageType] ?? null
  if (imageType === 0) return 'png'
  if (imageType === 1) return 'jpg'
  if (imageType === 2) return 'svg'
  if (imageType === 3) return 'pdf'
  if (imageType === 7) return 'lottie'
  if (imageType === 8) return 'dotlottie'
  return null
}

const NO_EXPORT_SETTINGS: ExportSetting[] = []

export function extractExportSettings(nc: NodeChange): ExportSetting[] {
  const pluginSettings = readNodeChangePluginData(nc, exportSettings)
  if (pluginSettings) return pluginSettings
  const settings = nc.exportSettings as Array<Record<string, unknown>> | undefined
  if (!settings?.length) return NO_EXPORT_SETTINGS
  const result: ExportSetting[] = []
  for (const entry of settings) {
    const native = v.safeParse(nativeExportSettingSchema, entry)
    if (!native.success) continue
    const format = mapNativeImageType(native.output.imageType)
    if (format) result.push(exportSettingFromNative(native.output, format))
  }
  return result
}

/** An enum Kiwi decodes by name, or by its index in `names` when it is a number. */
function nativeEnum<const T extends string>(names: readonly T[], value: unknown): T | undefined {
  const name = typeof value === 'number' ? names[value] : value
  return names.find((candidate) => candidate === name)
}

const CONSTRAINT_TYPES = ['CONTENT_SCALE', 'CONTENT_WIDTH', 'CONTENT_HEIGHT'] as const
const SVG_ID_MODES = ['IF_NEEDED', 'ALWAYS'] as const

const nativeExportSettingSchema = v.looseObject({
  imageType: v.unknown(),
  suffix: v.optional(v.string()),
  constraint: v.optional(
    v.looseObject({ type: v.unknown(), value: v.optional(v.pipe(v.number(), v.finite())) })
  ),
  contentsOnly: v.optional(v.boolean()),
  useAbsoluteBounds: v.optional(v.boolean()),
  colorProfile: v.optional(v.unknown()),
  svgOutlineText: v.optional(v.boolean()),
  svgIDMode: v.optional(v.unknown()),
  svgForceStrokeMasks: v.optional(v.boolean())
})

/** Figma's export options as the model keeps them; an option Figma left out reads as its default. */
function exportSettingFromNative(
  native: v.InferOutput<typeof nativeExportSettingSchema>,
  format: ExportFormatId
): ExportSetting {
  const constraint = nativeEnum(CONSTRAINT_TYPES, native.constraint?.type) ?? 'CONTENT_SCALE'
  const value = native.constraint?.value
  const svgIDMode = nativeEnum(SVG_ID_MODES, native.svgIDMode)
  const sized = constraint !== 'CONTENT_SCALE' && value !== undefined
  return compactExportSetting({
    // Clamp native CONTENT_SCALE too: malformed .fig data can carry huge multipliers.
    scale: constraint === 'CONTENT_SCALE' && value !== undefined ? clampExportScale(value) : 1,
    format,
    size: sized ? { type: constraint === 'CONTENT_WIDTH' ? 'WIDTH' : 'HEIGHT', value } : undefined,
    suffix: native.suffix,
    contentsOnly: native.contentsOnly,
    useAbsoluteBounds: native.useAbsoluteBounds,
    colorProfile: nativeEnum(EXPORT_COLOR_PROFILE_NAMES, native.colorProfile),
    svgOutlineText: native.svgOutlineText,
    svgIdAttribute: svgIDMode === undefined ? undefined : svgIDMode === 'ALWAYS',
    svgSimplifyStroke:
      native.svgForceStrokeMasks === undefined ? undefined : !native.svgForceStrokeMasks
  })
}

const EMPTY_PLUGIN_DATA: PluginDataEntry[] = []

export function extractPluginData(nc: NodeChange): PluginDataEntry[] {
  const entries = nc.pluginData
  if (!entries?.length) return EMPTY_PLUGIN_DATA
  return entries.map((entry) => ({
    pluginId: entry.pluginID,
    key: entry.key,
    value: entry.value
  }))
}

export function extractLibrarySource(nc: NodeChange): SceneNode['librarySource'] {
  return readNodeChangePluginData(nc, librarySource) ?? null
}

export function extractLibraryLayerId(nc: NodeChange): SceneNode['libraryLayerId'] {
  return readNodeChangePluginData(nc, libraryLayer) ?? null
}

export function applyLibrarySourcePluginData(node: SceneNode): void {
  if (node.librarySource !== null || hasPluginData(node.pluginData, librarySource))
    node.pluginData = withPluginData(
      node.pluginData,
      librarySource,
      node.librarySource ?? undefined
    )
  if (node.libraryLayerId !== null || hasPluginData(node.pluginData, libraryLayer))
    node.pluginData = withPluginData(
      node.pluginData,
      libraryLayer,
      node.libraryLayerId ?? undefined
    )
}

const EMPTY_RELAUNCH_DATA: PluginRelaunchDataEntry[] = []

export function extractPluginRelaunchData(nc: NodeChange): PluginRelaunchDataEntry[] {
  const entries = nc.pluginRelaunchData
  if (!entries?.length) return EMPTY_RELAUNCH_DATA
  return entries.map((entry) => ({
    pluginId: entry.pluginID,
    command: entry.command,
    message: entry.message,
    isDeleted: entry.isDeleted
  }))
}

export function mergePluginData(pluginData: PluginDataEntry[]): PluginData[] {
  return pluginData.map((entry) => ({
    pluginID: entry.pluginId,
    key: entry.key,
    value: entry.value
  }))
}

export function serializePluginRelaunchData(
  entries: PluginRelaunchDataEntry[]
): PluginRelaunchData[] {
  return entries.map((entry) => ({
    pluginID: entry.pluginId,
    command: entry.command,
    message: entry.message,
    isDeleted: entry.isDeleted
  }))
}
