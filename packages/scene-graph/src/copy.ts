/**
 * Typed shallow-copy helpers for Fill, Stroke, Effect, and StyleRun.
 *
 * These replace `structuredClone` for known scene-graph array types,
 * avoiding the ~24× overhead of the generic deep-clone algorithm.
 * Each helper spreads the top-level object and any nested objects
 * (color, offset, gradientStops, dashPattern, style) to ensure
 * no shared references between source and copy.
 */

import { readGeometryBlob } from './geometry'
import { cloneInstanceOverrideState } from './instances/overrides'
import { createDefaultSourceMetadata, sharedEmptyList, sharedEmptyRecord } from './node-defaults'
import type { Color } from './primitives'
import type {
  ArcData,
  ComponentPropertyDefinition,
  ConnectorControlPoint,
  ConnectorEndpoint,
  Effect,
  DerivedTextGlyph,
  FigmaShaderFields,
  Fill,
  GeometryPath,
  GradientStop,
  LayoutGrid,
  RelativeSize,
  SceneNode,
  SourceMetadata,
  Stroke,
  StyleRun,
  TextPathData,
  VectorNetwork,
  VectorRegion
} from './types'

// --- Individual copy functions ---

/** Generic over the paint shape so a stroke keeps its own fields while the paint deep-copies. */
export function copyFill<T extends Fill>(f: T): T {
  const copy: T = { ...f, color: { ...f.color } }
  if (f.gradientStops) copy.gradientStops = f.gradientStops.map(copyGradientStop)
  if (f.gradientTransform) copy.gradientTransform = { ...f.gradientTransform }
  if (f.imageTransform) copy.imageTransform = { ...f.imageTransform }
  if (f.filters) copy.filters = { ...f.filters }
  if (f.patternSpacing) copy.patternSpacing = { ...f.patternSpacing }
  if (f.noiseSize) copy.noiseSize = { ...f.noiseSize }
  copyFigmaShaderFields(f, copy)
  return copy
}

function copyFigmaShaderFields(source: FigmaShaderFields, copy: FigmaShaderFields): void {
  if (source.customEffectAssetRef) copy.customEffectAssetRef = { ...source.customEffectAssetRef }
  if (source.componentPropAssignments)
    copy.componentPropAssignments = structuredClone(source.componentPropAssignments)
}

export function copyStroke(s: Stroke): Stroke {
  const copy = copyFill(s)
  if (s.dashPattern) {
    copy.dashPattern = [...s.dashPattern]
  }
  return copy
}

export function copyEffect(e: Effect): Effect {
  const copy: Effect = { ...e, color: { ...e.color }, offset: { ...e.offset } }
  if (e.glass) copy.glass = { ...e.glass }
  if (e.noise) copy.noise = structuredClone(e.noise)
  if (e.texture) copy.texture = structuredClone(e.texture)
  if (e.shader) copy.shader = { ...e.shader }
  copyFigmaShaderFields(e, copy)
  if (e.progressive) {
    copy.progressive = {
      startRadius: e.progressive.startRadius,
      startOffset: { ...e.progressive.startOffset },
      endOffset: { ...e.progressive.endOffset }
    }
  }
  return copy
}

export function copyStyleRun(r: StyleRun): StyleRun {
  const copy: StyleRun = {
    ...r,
    style: {
      ...r.style,
      fills: r.style.fills ? r.style.fills.map(copyFill) : undefined,
      textDecorationFills: r.style.textDecorationFills
        ? r.style.textDecorationFills.map(copyFill)
        : undefined,
      fontVariations: r.style.fontVariations
        ? r.style.fontVariations.map((v) => ({ ...v }))
        : undefined,
      fontFeatures: r.style.fontFeatures ? r.style.fontFeatures.map((v) => ({ ...v })) : undefined
    }
  }
  if (r.style.hyperlink) copy.style.hyperlink = { ...r.style.hyperlink }
  if (r.style.lineHeight) copy.style.lineHeight = { ...r.style.lineHeight }
  if (r.style.letterSpacing) copy.style.letterSpacing = { ...r.style.letterSpacing }
  if (r.style.boundVariables) copy.style.boundVariables = { ...r.style.boundVariables }
  return copy
}

// --- Array copy functions ---

const internalCopySources = new WeakMap<object, object>()

/** Record immutable lineage for an internal deep copy without sharing mutable values. */
export function markCopySource<T extends object>(source: T, copy: T): T {
  internalCopySources.set(copy, internalCopySources.get(source) ?? source)
  return copy
}

/** Compare internal deep copies in O(1) without traversing large paint or text payloads. */
export function hasSameCopySource(left: object, right: object): boolean {
  if (left === right) return true
  return (internalCopySources.get(left) ?? left) === (internalCopySources.get(right) ?? right)
}

export function copyFills(fills: Fill[]): Fill[] {
  return fills.map(copyFill)
}

export function copyStrokes(strokes: Stroke[]): Stroke[] {
  return strokes.map(copyStroke)
}

export function copyEffects(effects: Effect[]): Effect[] {
  return effects.map(copyEffect)
}

/**
 * Copies of `effects` with every color they hold passed through `map`: each effect's own and a
 * duotone noise's second color. `map` is told where each sits, `0` or `0.noise` for the first.
 */
export function mapEffectColors(
  effects: Effect[],
  map: (color: Color, slot: string) => Color
): Effect[] {
  return copyEffects(effects).map((effect, index) => {
    const next = { ...effect, color: map(effect.color, `${index}`) }
    if (effect.noise?.secondaryColor) {
      next.noise = {
        ...effect.noise,
        secondaryColor: map(effect.noise.secondaryColor, `${index}.noise`)
      }
    }
    return next
  })
}

export function copyLayoutGrids(grids: LayoutGrid[]): LayoutGrid[] {
  return grids.map((grid) => ({ ...grid, color: grid.color ? { ...grid.color } : undefined }))
}

export function copyStyleRuns(runs: StyleRun[]): StyleRun[] {
  return runs.map(copyStyleRun)
}

/** A region, with new loops when given, keeping its own paints and fill style. */
export function copyVectorRegion(
  region: VectorRegion,
  loops = region.loops.map((loop) => [...loop])
): VectorRegion {
  const copy: VectorRegion = { windingRule: region.windingRule, loops }
  if (region.fills) copy.fills = copyFills(region.fills)
  if (region.fillStyleId) copy.fillStyleId = region.fillStyleId
  return copy
}

/** Deep-copy a VectorNetwork, stripping any Vue Proxy wrappers. */
export function cloneVectorNetwork(vn: VectorNetwork): VectorNetwork {
  return {
    vertices: vn.vertices.map((v) => ({ ...v })),
    segments: vn.segments.map((s) => ({
      ...s,
      tangentStart: { ...s.tangentStart },
      tangentEnd: { ...s.tangentEnd }
    })),
    regions: vn.regions.map((r) => copyVectorRegion(r))
  }
}

export function copyGeometryPaths(paths: GeometryPath[]): GeometryPath[] {
  return paths.map((p) => ({ windingRule: p.windingRule, commandsBlob: p.commandsBlob.slice() }))
}

/**
 * Affine-transform every coordinate pair in a path command blob (returns a
 * copy): (x, y) → (m00·x + m01·y + tx, m10·x + m11·y + ty).
 * Command layout: 1=move/2=line (1 pair), 3=quad (2 pairs), 4=cubic (3 pairs)
 * — font-glyph blobs are quad-heavy, so skipping command 3 desyncs the walk.
 */
export function transformGeometryBlob(
  blob: Uint8Array,
  m00: number,
  m01: number,
  m10: number,
  m11: number,
  tx = 0,
  ty = 0
): Uint8Array {
  const out = blob.slice()
  const view = new DataView(out.buffer, out.byteOffset, out.byteLength)
  readGeometryBlob(out, (_, coords, offset) => {
    for (let i = 0; i < coords.length; i += 2) {
      const x = coords[i]
      const y = coords[i + 1]
      view.setFloat32(offset + i * 4, m00 * x + m01 * y + tx, true)
      view.setFloat32(offset + i * 4 + 4, m10 * x + m11 * y + ty, true)
    }
  })
  return out
}

export function transformGeometryPaths(
  paths: GeometryPath[],
  m00: number,
  m01: number,
  m10: number,
  m11: number,
  tx = 0,
  ty = 0
): GeometryPath[] {
  return paths.map((g) => ({
    windingRule: g.windingRule,
    commandsBlob: transformGeometryBlob(g.commandsBlob, m00, m01, m10, m11, tx, ty)
  }))
}

/**
 * Scale path command blob coordinates by (sx, sy).
 * Identity scale returns a deep copy (same as copyGeometryPaths).
 */
export function scaleGeometryPaths(paths: GeometryPath[], sx: number, sy: number): GeometryPath[] {
  if (sx === 1 && sy === 1) return copyGeometryPaths(paths)
  return transformGeometryPaths(paths, sx, 0, 0, sy)
}

// --- Internal helpers ---

/** Copy an optional array: non-empty → mapped, empty → [], undefined → undefined. */
function copyOpt<T, U>(arr: T[] | undefined, fn: (arr: T[]) => U[]): U[] | undefined {
  if (arr === undefined) return undefined
  return arr.length > 0 ? fn(arr) : []
}

function copyGradientStop(gs: GradientStop): GradientStop {
  return { color: { ...gs.color }, position: gs.position }
}

function copyObjectItems<T extends object>(items: T[]): T[] {
  return items.map((item) => ({ ...item }))
}

function copyNumberList(items: number[]): number[] {
  return [...items]
}

function copySpread<T extends object>(arr: T[] | undefined): T[] {
  return arr?.length ? copyObjectItems(arr) : []
}

function copyPropertyDefs(
  defs: ComponentPropertyDefinition[] | undefined
): ComponentPropertyDefinition[] {
  return (
    defs?.map((d) => ({
      ...d,
      variantOptions: d.variantOptions ? [...d.variantOptions] : undefined,
      preferredValues: d.preferredValues ? [...d.preferredValues] : undefined,
      slotSettings: d.slotSettings ? { ...d.slotSettings } : undefined
    })) ?? []
  )
}

/** Deep-copy path-text glyphs (fresh commandsBlob buffers). */
export function copyDerivedGlyphs(glyphs: DerivedTextGlyph[] | null): DerivedTextGlyph[] | null {
  return glyphs
    ? glyphs.map((g) => ({
        ...g,
        commandsBlob: new Uint8Array(g.commandsBlob),
        ...(g.emojiCodePoints ? { emojiCodePoints: [...g.emojiCodePoints] } : {})
      }))
    : null
}

// --- Complex structure copy functions ---
// These replace structuredClone for known types, avoiding its ~24× overhead.

export function copyConnectorEndpoint(endpoint: ConnectorEndpoint): ConnectorEndpoint {
  return { ...endpoint, position: { ...endpoint.position } }
}

function copyArcData(a: ArcData): ArcData {
  return { startingAngle: a.startingAngle, endingAngle: a.endingAngle, innerRadius: a.innerRadius }
}

// --- Deep-copy clone props ---

/**
 * Build the init props for a deep-copy clone of `src`.
 * Shares logic between SceneGraph.cloneTree and instance child cloning.
 * Explicitly deep-copies all mutable object/array fields that `...rest`
 * would otherwise share by reference. When adding a mutable SceneNode field,
 * add its copy behavior here or document why sharing is intentional.
 */
export type NodeCloneMode = 'deep' | 'fig-import'

/** A relative size, copied so a clone never shares it. */
function copyRelativeSize(size: RelativeSize | null): RelativeSize | null {
  return size && { ...size }
}

function hasOwnKeys(record: object): boolean {
  for (const key in record) if (Object.hasOwn(record, key)) return true
  return false
}

function copyMarkedFills(value: Fill[]): Fill[] {
  return markCopySource(value, copyFills(value))
}

function copyMarkedStrokes(value: Stroke[]): Stroke[] {
  return markCopySource(value, copyStrokes(value))
}

function copyMarkedEffects(value: Effect[]): Effect[] {
  return markCopySource(value, copyEffects(value))
}

function copyMarkedStyleRuns(value: StyleRun[]): StyleRun[] {
  return markCopySource(value, copyStyleRuns(value))
}

function copySourceMetadataDeep(source: SourceMetadata): SourceMetadata {
  const { fig } = source
  return {
    format: source.format,
    id: source.id,
    orderKey: source.orderKey,
    editedFields:
      source.editedFields.length > 0 ? [...source.editedFields] : sharedEmptyList<string>(),
    fig: {
      rawSize: fig.rawSize ? { ...fig.rawSize } : fig.rawSize,
      rawTransform: fig.rawTransform ? { ...fig.rawTransform } : fig.rawTransform,
      rawNodeFields: hasOwnKeys(fig.rawNodeFields)
        ? structuredClone(fig.rawNodeFields)
        : sharedEmptyRecord<unknown>(),
      layout: fig.layout ? structuredClone(fig.layout) : fig.layout,
      symbolOverrides:
        fig.symbolOverrides.length > 0
          ? structuredClone(fig.symbolOverrides)
          : sharedEmptyList<unknown>(),
      componentPropAssignments:
        fig.componentPropAssignments.length > 0
          ? structuredClone(fig.componentPropAssignments)
          : sharedEmptyList<unknown>(),
      hiddenSlotAssignments:
        fig.hiddenSlotAssignments.length > 0
          ? structuredClone(fig.hiddenSlotAssignments)
          : sharedEmptyList<unknown>(),
      derivedSymbolData:
        fig.derivedSymbolData.length > 0
          ? structuredClone(fig.derivedSymbolData)
          : sharedEmptyList<unknown>(),
      derivedSymbolDataLayoutVersion: fig.derivedSymbolDataLayoutVersion,
      uniformScaleFactor: fig.uniformScaleFactor
    }
  }
}

function copyConnectorControlPoints(points: ConnectorControlPoint[]): ConnectorControlPoint[] {
  return points.map((point) => ({ direction: point.direction, position: { ...point.position } }))
}

function copyTextPathData(data: TextPathData): TextPathData {
  return {
    network: cloneVectorNetwork(data.network),
    normalizedSize: { ...data.normalizedSize },
    tValue: data.tValue,
    forward: data.forward,
    ...(data.startSegment !== undefined ? { startSegment: data.startSegment } : {})
  }
}

/** Copies `source`, sharing its frozen empty lists and records. */
export function copySourceMetadataState(source: SourceMetadata): SourceMetadata {
  const { fig } = source
  return {
    ...source,
    editedFields:
      source.editedFields.length > 0 ? [...source.editedFields] : sharedEmptyList<string>(),
    fig: {
      ...fig,
      rawNodeFields: hasOwnKeys(fig.rawNodeFields)
        ? { ...fig.rawNodeFields }
        : sharedEmptyRecord<unknown>(),
      symbolOverrides:
        fig.symbolOverrides.length > 0 ? fig.symbolOverrides : sharedEmptyList<unknown>(),
      componentPropAssignments:
        fig.componentPropAssignments.length > 0
          ? fig.componentPropAssignments
          : sharedEmptyList<unknown>(),
      hiddenSlotAssignments:
        fig.hiddenSlotAssignments.length > 0
          ? fig.hiddenSlotAssignments
          : sharedEmptyList<unknown>(),
      derivedSymbolData:
        fig.derivedSymbolData.length > 0 ? fig.derivedSymbolData : sharedEmptyList<unknown>()
    }
  }
}

/**
 * A snapshot of a layer's state: a shallow copy whose fields the graph edits in place — its child
 * list, source metadata (with its raw payload record), and instance override maps — are copied,
 * and whose empty lists and records are the shared frozen ones. Values the graph replaces whole
 * are shared, as recording and rollback contract with scene values.
 */
export function copyNodeState(src: SceneNode): SceneNode {
  return {
    ...src,
    childIds: src.childIds.length > 0 ? [...src.childIds] : sharedEmptyList<string>(),
    source: copySourceMetadataState(src.source),
    instanceOverrides: cloneInstanceOverrideState(src.instanceOverrides)
  }
}

// eslint-disable-next-line complexity -- one copier covers every mutable node field
export function cloneNodeProps(
  src: SceneNode,
  componentId: string | null,
  mode: NodeCloneMode = 'deep'
): Partial<SceneNode> {
  const { id: _id, parentId: _parentId, childIds: _childIds, ...rest } = src
  const props: Partial<SceneNode> = rest
  if (componentId !== null) props.componentId = componentId
  props.boundVariables = { ...src.boundVariables }
  props.variableBindingScales = { ...src.variableBindingScales }
  props.variableAssignmentScales = { ...src.variableAssignmentScales }
  props.variableModes = { ...src.variableModes }
  props.instanceOverrides = cloneInstanceOverrideState(src.instanceOverrides)
  props.componentPropertyAssignments = { ...src.componentPropertyAssignments }
  props.componentPropertyValues = { ...src.componentPropertyValues }
  if (mode === 'fig-import') {
    props.source = createDefaultSourceMetadata()
    return props
  }
  props.fills = copyOpt(src.fills, copyMarkedFills)
  props.strokes = copyOpt(src.strokes, copyMarkedStrokes)
  props.effects = copyOpt(src.effects, copyMarkedEffects)
  props.layoutGrids = copyOpt(src.layoutGrids, copyLayoutGrids)
  props.guides = copyOpt(src.guides, copyObjectItems)
  props.styleRuns = copyOpt(src.styleRuns, copyMarkedStyleRuns)
  // Generated instance descendants have no independent Figma provenance. Retaining the source
  // component's opaque raw payload here duplicates megabytes of metadata per instance.
  props.source =
    componentId === null ? copySourceMetadataDeep(src.source) : createDefaultSourceMetadata()
  props.dashPattern = copyOpt(src.dashPattern, copyNumberList)
  props.fontVariations = copyOpt(src.fontVariations, copyObjectItems)
  props.lineHeight = src.lineHeight && { ...src.lineHeight }
  props.letterSpacing = { ...src.letterSpacing }
  props.fontFeatures = copyOpt(src.fontFeatures, copyObjectItems)
  props.textParagraphs = copyOpt(src.textParagraphs, copyObjectItems)
  props.textDecorationFills = copyOpt(src.textDecorationFills, copyFills)
  props.fillGeometry = copyOpt(src.fillGeometry, copyGeometryPaths)
  props.strokeGeometry = copyOpt(src.strokeGeometry, copyGeometryPaths)
  props.gridTemplateColumns = copySpread(src.gridTemplateColumns)
  props.gridTemplateRows = copySpread(src.gridTemplateRows)
  props.componentPropertyDefinitions = copyPropertyDefs(src.componentPropertyDefinitions)
  props.componentPropertyReferences = copySpread(src.componentPropertyReferences)
  props.symbolLinks = copySpread(src.symbolLinks)
  props.variantPropSpecs = copySpread(src.variantPropSpecs)
  props.pluginData = copySpread(src.pluginData)
  props.pluginRelaunchData = copySpread(src.pluginRelaunchData)
  props.exportSettings = copySpread(src.exportSettings)
  // A copy is a live layer, even of a main component kept for its instances.
  props.deletedFrom = []
  // Generated instance descendants have no status of their own.
  props.status = componentId === null ? src.status : null
  props.derivedLayout = src.derivedLayout ? { ...src.derivedLayout } : null
  props.arcData = src.arcData ? copyArcData(src.arcData) : null
  props.vectorNetwork = src.vectorNetwork ? cloneVectorNetwork(src.vectorNetwork) : null
  props.textPicture = src.textPicture ? new Uint8Array(src.textPicture) : null
  props.derivedTextGlyphs = src.derivedTextGlyphs
    ? markCopySource(src.derivedTextGlyphs, copyDerivedGlyphs(src.derivedTextGlyphs) ?? [])
    : null
  props.textPathData = src.textPathData ? copyTextPathData(src.textPathData) : null
  props.textPathBox = src.textPathBox ? { ...src.textPathBox } : null
  props.gridPosition = src.gridPosition ? { ...src.gridPosition } : null
  props.targetAspectRatio = src.targetAspectRatio ? { ...src.targetAspectRatio } : null
  props.relativeWidth = copyRelativeSize(src.relativeWidth)
  props.relativeHeight = copyRelativeSize(src.relativeHeight)
  props.slide = src.slide ? structuredClone(src.slide) : null
  props.animation = src.animation ? structuredClone(src.animation) : null
  props.keyframeTracks = hasOwnKeys(src.keyframeTracks) ? structuredClone(src.keyframeTracks) : {}
  props.timeline = src.timeline ? structuredClone(src.timeline) : null
  props.motionPresets = src.motionPresets.length > 0 ? structuredClone(src.motionPresets) : []
  props.connectorStart = src.connectorStart ? copyConnectorEndpoint(src.connectorStart) : null
  props.connectorEnd = src.connectorEnd ? copyConnectorEndpoint(src.connectorEnd) : null
  props.connectorControlPoints = copyConnectorControlPoints(src.connectorControlPoints)
  props.connectorCurveHandles = src.connectorCurveHandles
    ? structuredClone(src.connectorCurveHandles)
    : null
  props.connectorLabelPosition = src.connectorLabelPosition
    ? { ...src.connectorLabelPosition }
    : null
  return props
}
