/* eslint-disable max-lines -- record bindings, scales, and occurrence claims share one contract */
import { guidString } from '#fig/document/guid'
import { effectiveFigmaRawNodeFields } from '#fig/source-metadata'
import { isPlainObject } from 'es-toolkit'
import { uniqBy } from 'es-toolkit/array'
import { invert } from 'es-toolkit/object'

import type { GUID } from '@open-pencil/kiwi/fig'
import type { Effect as KiwiEffect, VariableConsumptionEntry } from '@open-pencil/kiwi/fig/codec'
import { stringToGuid } from '@open-pencil/kiwi/fig/guid'
import type {
  SceneNode,
  SceneGraph,
  TextBindableField,
  TextBoundVariables,
  Variable,
  VariableType
} from '@open-pencil/scene-graph'
import { sharedEmptyRecord } from '@open-pencil/scene-graph/node-defaults'
import { boundNumberValue, isNumericVariableBindingField } from '@open-pencil/scene-graph/variables'

import { cloneRecord } from '../clone'
import { effectBindingScalesFromKiwi } from './effects'
import {
  linearVariableExpression,
  multipliedVariableData,
  staticVariableData,
  visitVariableReferences
} from './expression'
import { mergeVariableModeMaps } from './maps'

export const VARIABLE_BINDING_FIELDS: Record<string, string> = {
  cornerRadius: 'CORNER_RADIUS',
  topLeftRadius: 'RECTANGLE_TOP_LEFT_CORNER_RADIUS',
  topRightRadius: 'RECTANGLE_TOP_RIGHT_CORNER_RADIUS',
  bottomLeftRadius: 'RECTANGLE_BOTTOM_LEFT_CORNER_RADIUS',
  bottomRightRadius: 'RECTANGLE_BOTTOM_RIGHT_CORNER_RADIUS',
  strokeWeight: 'STROKE_WEIGHT',
  borderTopWeight: 'BORDER_TOP_WEIGHT',
  borderBottomWeight: 'BORDER_BOTTOM_WEIGHT',
  borderLeftWeight: 'BORDER_LEFT_WEIGHT',
  borderRightWeight: 'BORDER_RIGHT_WEIGHT',
  itemSpacing: 'STACK_SPACING',
  paddingLeft: 'STACK_PADDING_LEFT',
  paddingTop: 'STACK_PADDING_TOP',
  paddingRight: 'STACK_PADDING_RIGHT',
  paddingBottom: 'STACK_PADDING_BOTTOM',
  counterAxisSpacing: 'STACK_COUNTER_SPACING',
  gridRowGap: 'GRID_ROW_GAP',
  gridColumnGap: 'GRID_COLUMN_GAP',
  text: 'TEXT_DATA',
  visible: 'VISIBLE',
  opacity: 'OPACITY',
  width: 'WIDTH',
  height: 'HEIGHT',
  minWidth: 'MIN_WIDTH',
  maxWidth: 'MAX_WIDTH',
  minHeight: 'MIN_HEIGHT',
  maxHeight: 'MAX_HEIGHT',
  x: 'X_POSITION',
  y: 'Y_POSITION',
  rotation: 'ROTATION',
  fontSize: 'FONT_SIZE',
  letterSpacing: 'LETTER_SPACING',
  lineHeight: 'LINE_HEIGHT',
  fontFamily: 'FONT_FAMILY'
}

/**
 * Kiwi's field for each binding a text style's record holds beyond a layer's. Figma writes a face
 * bound by weight as FONT_STYLE too, to a number variable, which tells the two apart.
 */
const FACE_FIELDS: ReadonlySet<string> = new Set(['fontStyle', 'fontWeight'])

const TEXT_STYLE_BINDING_FIELDS: Readonly<Record<string, string>> = {
  fontStyle: 'FONT_STYLE',
  fontWeight: 'FONT_STYLE',
  paragraphSpacing: 'PARAGRAPH_SPACING',
  paragraphIndent: 'PARAGRAPH_INDENT'
}

/** The text style field a record's entry binds where a layer's table has none. */
function textStyleBindingField(entry: VariableConsumptionEntry): string | undefined {
  if (entry.variableField === 'FONT_STYLE')
    return entry.variableData?.resolvedDataType === 'FLOAT' ? 'fontWeight' : 'fontStyle'
  if (entry.variableField === 'PARAGRAPH_SPACING') return 'paragraphSpacing'
  if (entry.variableField === 'PARAGRAPH_INDENT') return 'paragraphIndent'
  return undefined
}

/**
 * The scene fields a record's entry speaks for: a layer's field, and for a text style the face
 * and paragraph fields too. FONT_STYLE stands for the face whether bound by style or by weight.
 */
export function consumptionEntryFields(
  entry: VariableConsumptionEntry,
  textStyle: boolean
): string[] {
  const field = entry.variableField && VARIABLE_BINDING_FIELDS_INVERSE[entry.variableField]
  if (field) return [field]
  if (!textStyle) return []
  if (entry.variableField === 'FONT_STYLE') return ['fontStyle', 'fontWeight']
  const styleField = textStyleBindingField(entry)
  return styleField ? [styleField] : []
}

const textStyleConsumptionCache = new WeakMap<
  VariableConsumptionEntry,
  { field: string; variableId: string } | null
>()

/** A text style record's binding that a layer's table does not read, by variable ID. */
export function resolveTextStyleConsumptionEntry(
  entry: VariableConsumptionEntry
): { field: string; variableId: string } | undefined {
  let cached = textStyleConsumptionCache.get(entry)
  if (cached === undefined) {
    const field = textStyleBindingField(entry)
    const guid = field ? linearVariableExpression(entry.variableData)?.reference?.guid : undefined
    cached = field && guid ? { field, variableId: guidString(guid) } : null
    textStyleConsumptionCache.set(entry, cached)
  }
  return cached ?? undefined
}

export const VARIABLE_BINDING_FIELDS_INVERSE: Record<string, string> = Object.fromEntries(
  Object.entries(VARIABLE_BINDING_FIELDS).map(([field, kiwiField]) => [kiwiField, field])
)

export const VARIABLE_CONSUMPTION_MAPS = [
  'variableConsumptionMap',
  'parameterConsumptionMap'
] as const

export interface VariableConsumptionSource extends Record<string, unknown> {
  variableConsumptionMap?: { entries?: VariableConsumptionEntry[] }
  parameterConsumptionMap?: { entries?: VariableConsumptionEntry[] }
}

/** Modern parameter entries follow legacy entries and can explicitly clear them. */
/**
 * A bound opacity is authored as a percentage and stored as a unit fraction, so every
 * conversion between the two forms goes through this factor.
 */
const OPACITY_UNIT_PER_PERCENT = 0.01

/** Only an alias or an expression carries a variable reference worth resolving. */
export function referencesVariable(dataType: string | undefined): boolean {
  return dataType === 'ALIAS' || dataType === 'EXPRESSION'
}

/** Stands for a consumption map a record leaves out, as a cache key. */
const NO_MAP = {}

function cacheKey(map: unknown): object {
  return typeof map === 'object' && map !== null ? map : NO_MAP
}

/**
 * Each pair of consumption maps' entries, by the maps: a layer's reader asks for the same record's
 * entries several times, and maps are replaced, never edited in place.
 */
const consumptionEntries = new WeakMap<
  object,
  WeakMap<object, readonly VariableConsumptionEntry[]>
>()

export function variableConsumptionEntries(
  node: VariableConsumptionSource
): readonly VariableConsumptionEntry[] {
  if (!node.variableConsumptionMap && !node.parameterConsumptionMap)
    return EMPTY_CONSUMPTION_ENTRIES
  const variables = cacheKey(node.variableConsumptionMap)
  const parameters = cacheKey(node.parameterConsumptionMap)
  let byParameters = consumptionEntries.get(variables)
  const known = byParameters?.get(parameters)
  if (known) return known
  const entries = readConsumptionEntries(node)
  if (!byParameters) consumptionEntries.set(variables, (byParameters = new WeakMap()))
  byParameters.set(parameters, entries)
  return entries
}

function readConsumptionEntries(
  node: VariableConsumptionSource
): readonly VariableConsumptionEntry[] {
  const incoming = node.parameterConsumptionMap?.entries
  const legacy = node.variableConsumptionMap?.entries
  if (!legacy?.length && !incoming?.length) return EMPTY_CONSUMPTION_ENTRIES
  const unkeyed: VariableConsumptionEntry[] = []
  let keyed: VariableConsumptionEntry[] | undefined
  let fields: Partial<Record<string, number>> | undefined
  const add = (entries: readonly VariableConsumptionEntry[] | undefined): void => {
    if (!entries) return
    for (const entry of entries) {
      const field = entry.variableField
      if (!field) {
        unkeyed.push(entry)
        continue
      }
      fields ??= Object.create(null) as Record<string, number>
      keyed ??= []
      const at = fields[field]
      if (at === undefined) {
        fields[field] = keyed.length
        keyed.push(entry)
      } else keyed[at] = entry
    }
  }
  add(legacy)
  add(incoming)
  if (!keyed) return unkeyed
  if (unkeyed.length === 0) return keyed
  for (const entry of keyed) unkeyed.push(entry)
  return unkeyed
}
/**
 * `base`'s entries with `patch`'s laid over them, a field's later entry taking its earlier one's
 * place; `undefined` when `patch` has none.
 */
const mergedEntryCache = new WeakMap<object, WeakMap<object, readonly VariableConsumptionEntry[]>>()

function mergedVariableConsumptionEntries(
  base: VariableConsumptionSource,
  patch: VariableConsumptionSource
): readonly VariableConsumptionEntry[] | undefined {
  const incoming = variableConsumptionEntries(patch)
  if (incoming.length === 0) return undefined
  const baseEntries = variableConsumptionEntries(base)
  if (baseEntries.length === 0) return incoming
  let byPatch = mergedEntryCache.get(baseEntries)
  const cached = byPatch?.get(incoming)
  if (cached) return cached
  const entries: VariableConsumptionEntry[] = []
  const byField = new Map<string, number>()
  const add = (entry: VariableConsumptionEntry): void => {
    const at = entry.variableField ? byField.get(entry.variableField) : undefined
    if (at !== undefined) {
      entries[at] = entry
      return
    }
    if (entry.variableField) byField.set(entry.variableField, entries.length)
    entries.push(entry)
  }
  for (const entry of baseEntries) add(entry)
  for (const entry of incoming) add(entry)
  if (!byPatch) {
    byPatch = new WeakMap()
    mergedEntryCache.set(baseEntries, byPatch)
  }
  byPatch.set(incoming, entries)
  return entries
}

const NO_CONSUMPTION_MAPS: Record<string, unknown> = Object.freeze({})
const consumptionMapByEntries = new WeakMap<
  object,
  { entries: readonly VariableConsumptionEntry[] }
>()

function consumptionMapOf(entries: readonly VariableConsumptionEntry[]) {
  let map = consumptionMapByEntries.get(entries)
  if (!map) {
    map = { entries }
    consumptionMapByEntries.set(entries, map)
  }
  return map
}

/** `base`'s consumption map with `patch`'s entries laid over it, each entry a copy. */
export function mergeVariableConsumptionMaps(
  base: VariableConsumptionSource,
  patch: VariableConsumptionSource
): Record<string, unknown> {
  const entries = mergedVariableConsumptionEntries(base, patch)
  // VariableDataMap carries nothing but its entries, so the merged list is the whole map.
  return entries
    ? {
        parameterConsumptionMap: {
          entries: entries.map((entry) => cloneRecord(entry))
        }
      }
    : NO_CONSUMPTION_MAPS
}

/**
 * `mergeVariableConsumptionMaps` for a layer the reader builds, sharing the entries rather than
 * copying them: the reader replaces entries and never changes one in place.
 */
export function shareVariableConsumptionMaps(
  base: VariableConsumptionSource,
  patch: VariableConsumptionSource
): Record<string, unknown> {
  const entries = mergedVariableConsumptionEntries(base, patch)
  return entries ? { parameterConsumptionMap: consumptionMapOf(entries) } : NO_CONSUMPTION_MAPS
}

export function claimedVariableMaps(
  layer: VariableConsumptionSource,
  claim: VariableConsumptionSource
): Record<string, unknown> {
  const consumption = shareVariableConsumptionMaps(layer, claim)
  if (!('variableModeBySetMap' in claim)) return consumption
  const modes = mergeVariableModeMaps(layer, claim)
  if (consumption === NO_CONSUMPTION_MAPS) return { ...modes }
  return { ...consumption, ...modes }
}

const VARIABLE_TYPES = [
  'COLOR',
  'FLOAT',
  'STRING',
  'BOOLEAN'
] as const satisfies readonly VariableType[]

function isVariableType(type: string | undefined): type is VariableType {
  return VARIABLE_TYPES.some((known) => known === type)
}

export function entryNamesVariable(entry: VariableConsumptionEntry, variableId: string): boolean {
  let named = false
  visitVariableReferences(entry.variableData, (reference) => {
    named ||= reference.guid !== undefined && guidString(reference.guid) === variableId
  })
  return named
}

function archivedVariableType(
  sources: readonly VariableConsumptionSource[],
  variableId: string
): VariableType | undefined {
  const types: Array<string | undefined> = []
  const collect = (reference: { guid?: GUID }, data: { resolvedDataType?: string }) => {
    if (reference.guid !== undefined && guidString(reference.guid) === variableId) {
      types.push(data.resolvedDataType)
    }
  }
  for (const source of sources) {
    for (const entry of variableConsumptionEntries(source)) {
      visitVariableReferences(entry.variableData, collect)
    }
  }
  return types.find(isVariableType)
}

function singleTypeOfField(field: string): VariableType | undefined {
  if (isNumericVariableBindingField(field)) {
    return 'FLOAT'
  }
  if (field === 'fontFamily') {
    return 'STRING'
  }
  return undefined
}

function boundVariable(
  node: SceneNode,
  field: string,
  variableId: string,
  graph: SceneGraph
): Pick<Variable, 'id' | 'type'> | undefined {
  const held = graph.variables.get(variableId)
  if (held) {
    return held
  }
  const type =
    archivedVariableType([effectiveFigmaRawNodeFields(node)], variableId) ??
    singleTypeOfField(field)
  return type && { id: variableId, type }
}

export function variableBindingEntry(
  field: string,
  node: SceneNode,
  graph: SceneGraph,
  ids?: Map<string, GUID>,
  multiplier = 1,
  expression = false
): VariableConsumptionEntry | undefined {
  const variableField = VARIABLE_BINDING_FIELDS[field]
  if (!variableField) {
    return undefined
  }
  const variableId = node.boundVariables[field]
  if (!variableId) {
    return { variableField }
  }
  const variable = boundVariable(node, field, variableId, graph)
  return variable && consumptionEntry(variableField, variable, graph, ids, multiplier, expression)
}

/** Kiwi's field for each text field a range of characters binds, where Kiwi has one. */
export const TEXT_RUN_BINDING_FIELDS = {
  fontFamily: 'FONT_FAMILY',
  fontStyle: 'FONT_STYLE',
  fontSize: 'FONT_SIZE',
  letterSpacing: 'LETTER_SPACING',
  lineHeight: 'LINE_HEIGHT',
  paragraphSpacing: 'PARAGRAPH_SPACING',
  paragraphIndent: 'PARAGRAPH_INDENT'
} as const satisfies Partial<Record<TextBindableField, string>>

const TEXT_RUN_BINDING_FIELDS_INVERSE: Partial<Record<string, TextBindableField>> =
  invert(TEXT_RUN_BINDING_FIELDS)

/** The entries a range of characters' bindings are written with, in its style override. */
/** The type each text run field's variable holds; a face bound by weight shows in the record. */
const TEXT_RUN_FIELD_TYPES: Readonly<Record<keyof typeof TEXT_RUN_BINDING_FIELDS, VariableType>> = {
  fontFamily: 'STRING',
  fontStyle: 'STRING',
  fontSize: 'FLOAT',
  letterSpacing: 'FLOAT',
  lineHeight: 'FLOAT',
  paragraphSpacing: 'FLOAT',
  paragraphIndent: 'FLOAT'
}

export function isTextRunBindingField(
  field: string
): field is keyof typeof TEXT_RUN_BINDING_FIELDS {
  return Object.hasOwn(TEXT_RUN_BINDING_FIELDS, field)
}

/**
 * The style overrides of the text a layer was read with. They stay in its record after the text
 * is rewritten, and name the type of each variable its ranges bound.
 */
function savedTextRuns(node: SceneNode): VariableConsumptionSource[] {
  const textData = node.source.fig.rawNodeFields.textData
  const table = isPlainObject(textData) ? textData.styleOverrideTable : undefined
  return Array.isArray(table) ? table.filter(isPlainObject) : []
}

/**
 * A range's bindings as Figma writes them. A variable the file does not hold, such as one of a
 * library, keeps its binding with the type the record saved or the field holds.
 */
export function textRunVariableEntries(
  node: SceneNode,
  bound: TextBoundVariables,
  graph: SceneGraph,
  ids?: Map<string, GUID>
): VariableConsumptionEntry[] {
  return Object.entries(bound).flatMap(([field, variableId]) => {
    if (!variableId || !isTextRunBindingField(field)) return []
    const variable = graph.variables.get(variableId) ?? {
      id: variableId,
      type: archivedVariableType(savedTextRuns(node), variableId) ?? TEXT_RUN_FIELD_TYPES[field]
    }
    return [consumptionEntry(TEXT_RUN_BINDING_FIELDS[field], variable, graph, ids)]
  })
}

/** The text fields a style override binds, by variable ID. */
export function textRunVariableBindings(override: VariableConsumptionSource): TextBoundVariables {
  const bound: TextBoundVariables = {}
  for (const entry of variableConsumptionEntries(override)) {
    const field = entry.variableField && TEXT_RUN_BINDING_FIELDS_INVERSE[entry.variableField]
    const guid = field ? linearVariableExpression(entry.variableData)?.reference?.guid : undefined
    if (field && guid) bound[field] = guidString(guid)
  }
  return bound
}

/**
 * How a record names a variable it uses, as Figma writes it: a library variable by its key,
 * even where the file holds a copy of it, and a local one by its record.
 */
export function variableAlias(
  graph: SceneGraph,
  variableId: string,
  ids?: ReadonlyMap<string, GUID>
): { guid: GUID } | { assetRef: { key: string; version?: string } } {
  const variable = graph.variables.get(variableId)
  if (variable?.key) {
    return {
      assetRef: { key: variable.key, ...(variable.version ? { version: variable.version } : {}) }
    }
  }
  return { guid: ids?.get(variableId) ?? stringToGuid(variableId) }
}

function consumptionEntry(
  variableField: string,
  variable: Pick<Variable, 'id' | 'type'>,
  graph: SceneGraph,
  ids?: Map<string, GUID>,
  multiplier = 1,
  expression = false
): VariableConsumptionEntry {
  if (!Number.isFinite(multiplier)) throw new Error('Non-finite variable binding multiplier')
  const alias = {
    dataType: 'ALIAS',
    resolvedDataType: variable.type,
    value: { alias: variableAlias(graph, variable.id, ids) }
  }
  // Figma's layer panel tests a variable bound to visibility with IS_TRUTHY, and writes a number
  // or boolean bound to text content as STRINGIFY.
  let conversion: 'IS_TRUTHY' | 'STRINGIFY' | undefined
  if (variableField === 'VISIBLE') conversion = 'IS_TRUTHY'
  else if (variableField === 'TEXT_DATA' && variable.type !== 'STRING') conversion = 'STRINGIFY'
  if (conversion) {
    return {
      variableField,
      variableData: {
        dataType: 'EXPRESSION',
        resolvedDataType: conversion === 'IS_TRUTHY' ? 'BOOLEAN' : 'STRING',
        value: {
          expressionValue: { expressionFunction: conversion, expressionArguments: [alias] }
        }
      }
    }
  }
  if (variable.type !== 'FLOAT' || (!expression && multiplier === 1))
    return { variableField, variableData: alias }
  return { variableField, variableData: multipliedVariableData(alias, multiplier) }
}

function numericBindingUnit(field: string, distanceScale: number): number {
  if (field === 'opacity') return OPACITY_UNIT_PER_PERCENT
  if (field === 'rotation') return 1
  return distanceScale
}

export function overrideVariableBindingEntry(
  field: string,
  target: SceneNode,
  owner: SceneNode,
  graph: SceneGraph,
  ids?: Map<string, GUID>
): VariableConsumptionEntry | undefined {
  const units = numericBindingUnit(field, owner.componentScale)
  const multiplier =
    target.variableBindingScales[field] === undefined
      ? 1
      : target.variableBindingScales[field] / units
  return variableBindingEntry(field, target, graph, ids, multiplier)
}

const EMPTY_CONSUMPTION_ENTRIES: VariableConsumptionEntry[] = []

export function exportedVariableConsumptionEntries(
  node: SceneNode,
  graph: SceneGraph,
  ids?: Map<string, GUID>
): VariableConsumptionEntry[] {
  const textStyle = node.sharedStyleType === 'TEXT'
  const boundFields = Object.keys(node.boundVariables)
  const raw = effectiveFigmaRawNodeFields(node)
  const rawEntries =
    raw.variableConsumptionMap === undefined && raw.parameterConsumptionMap === undefined
      ? EMPTY_CONSUMPTION_ENTRIES
      : variableConsumptionEntries(raw)
  let hasSavedBinding = false
  for (const entry of rawEntries)
    if (referencesVariable(entry.variableData?.dataType)) {
      hasSavedBinding = true
      break
    }
  if (boundFields.length === 0 && !hasSavedBinding) return EMPTY_CONSUMPTION_ENTRIES
  const fields = new Set(boundFields)
  // A field the saved record binds and the layer no longer does gets an entry that clears it.
  for (const entry of rawEntries) {
    if (!referencesVariable(entry.variableData?.dataType)) continue
    for (const field of consumptionEntryFields(entry, textStyle)) fields.add(field)
  }
  const entries = [...fields].flatMap((field) => {
    const styleField = textStyle ? TEXT_STYLE_BINDING_FIELDS[field] : undefined
    if (styleField) {
      // One FONT_STYLE entry holds the face, bound by weight or by style.
      const face = 'fontWeight' in node.boundVariables ? 'fontWeight' : 'fontStyle'
      const boundField = FACE_FIELDS.has(field) ? face : field
      const variableId = node.boundVariables[boundField]
      if (!variableId) return [{ variableField: styleField }]
      const variable = boundVariable(node, boundField, variableId, graph)
      return variable ? [consumptionEntry(styleField, variable, graph, ids)] : []
    }
    const multiplier =
      (node.variableBindingScales[field] ?? 1) /
      (field === 'opacity' ? OPACITY_UNIT_PER_PERCENT : 1)
    const entry = variableBindingEntry(
      field,
      node,
      graph,
      ids,
      multiplier,
      node.type === 'INSTANCE' && node.componentScale !== 1
    )
    return entry ? [entry] : []
  })
  return uniqBy(entries, (entry) => entry.variableField)
}

export interface ResolvedVariableConsumption {
  field: string
  variableId: string
  multiplier: number
}

const resolvedConsumptionCache = new WeakMap<
  VariableConsumptionEntry,
  ResolvedVariableConsumption | null
>()

export function resolveVariableConsumptionEntry(
  entry: VariableConsumptionEntry
): ResolvedVariableConsumption | undefined {
  let resolved = resolvedConsumptionCache.get(entry)
  if (resolved === undefined) {
    const field = entry.variableField
      ? VARIABLE_BINDING_FIELDS_INVERSE[entry.variableField]
      : undefined
    if (!field) {
      resolvedConsumptionCache.set(entry, null)
      return undefined
    }
    const data = staticVariableData(entry.variableData)
    const expression = linearVariableExpression(data)
    if (data?.value?.expressionValue && !expression?.reference)
      throw new Error('Variable expression must contain one alias')
    const guid = expression?.reference?.guid
    resolved = guid
      ? { field, variableId: guidString(guid), multiplier: expression.multiplier }
      : null
    resolvedConsumptionCache.set(entry, resolved)
  }
  return resolved ?? undefined
}

const EMPTY_SCALES: Record<string, number> = sharedEmptyRecord<number>()

export function sourceVariableBindingScales(
  source: VariableConsumptionSource & { effects?: readonly KiwiEffect[] }
): Record<string, number> {
  const entries = variableConsumptionEntries(source)
  const hasEffects = source.effects !== undefined && source.effects.length > 0
  if (entries.length === 0 && !hasEffects) return EMPTY_SCALES
  let scales: Record<string, number> | undefined
  for (const entry of entries) {
    const binding = resolveVariableConsumptionEntry(entry)
    if (binding && isNumericVariableBindingField(binding.field)) {
      ;(scales ??= {})[binding.field] =
        binding.multiplier * (binding.field === 'opacity' ? OPACITY_UNIT_PER_PERCENT : 1)
    }
  }
  const effectScales = hasEffects ? effectBindingScalesFromKiwi(source.effects) : undefined
  if (!effectScales || Object.keys(effectScales).length === 0) return scales ?? EMPTY_SCALES
  return scales ? { ...scales, ...effectScales } : effectScales
}

/** Omit identity conversions: most unscaled scopes need only percentage opacity units. */
export function numericVariableAssignmentScales(layoutScale = 1): Record<string, number> {
  if (layoutScale === 1) return EMPTY_SCALES
  return Object.fromEntries(
    Object.entries(numericVariableBindingScales(VARIABLE_BINDING_FIELDS, layoutScale)).filter(
      ([, scale]) => scale !== 1
    )
  )
}

/** Translate Figma numeric bindings into persistent scene-unit conversions. */
export function numericVariableBindingScales(
  bindings: Record<string, string>,
  layoutScale: number,
  declarationScales: Partial<Record<string, number>> = {}
): Record<string, number> {
  let scales: Record<string, number> | undefined
  for (const field in bindings) {
    if (!Object.hasOwn(bindings, field) || !isNumericVariableBindingField(field)) continue
    ;(scales ??= {})[field] = declarationScales[field] ?? numericBindingUnit(field, layoutScale)
  }
  return scales ?? {}
}

export function resolvedNumericBindingUpdate(
  field: string,
  value: number
): Partial<SceneNode> | undefined {
  if (field === 'opacity')
    return { opacity: Math.max(0, Math.min(1, value * OPACITY_UNIT_PER_PERCENT)) }
  return isNumericVariableBindingField(field)
    ? { [field]: boundNumberValue(field, value) }
    : undefined
}
