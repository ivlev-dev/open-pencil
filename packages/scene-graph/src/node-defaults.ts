import {
  BLACK,
  DEFAULT_FONT_FAMILY,
  DEFAULT_STROKE_MITER_LIMIT,
  DEFAULT_STROKE_WEIGHT
} from './constants'
import { createInstanceOverrideState } from './instances/overrides'
import { NO_LETTER_SPACING } from './text/lengths'
import type { NodeType, SceneNode, SourceMetadata } from './types'

/**
 * The empty list and record that every layer without one shares, frozen so that changing either
 * in place throws instead of changing every layer: a layer's lists and records are replaced,
 * never edited. A layer kept empties of its own before, about 20 objects and 700 bytes each.
 */
const EMPTY_LIST: never[] = []
const EMPTY_RECORD: Record<string, never> = {}
Object.freeze(EMPTY_LIST)
Object.freeze(EMPTY_RECORD)

/** A caller's list, or the shared empty one when it gives none or an empty one. */
function sharedList<T>(given: T[] | undefined): T[] {
  return given && given.length > 0 ? given : EMPTY_LIST
}

/** A caller's record, or the shared empty one when it gives none or an empty one. */
function sharedRecord<V>(given: Record<string, V> | undefined): Record<string, V> {
  if (given) for (const key in given) if (Object.hasOwn(given, key)) return given
  return EMPTY_RECORD
}

/** Whether a list or record is the shared empty one, which is never edited in place. */
export function isSharedEmpty(value: unknown): boolean {
  return value === EMPTY_LIST || value === EMPTY_RECORD
}

/** The shared frozen empty list a layer uses for an empty list field. */
export function sharedEmptyList<T>(): T[] {
  return EMPTY_LIST
}

/** The shared frozen empty record a layer uses for an empty record field. */
export function sharedEmptyRecord<V>(): Record<string, V> {
  return EMPTY_RECORD
}

/**
 * `source` with its empty lists and records swapped for the shared ones, as a new metadata object
 * when any is swapped, so the caller's is left as it was. The metadata object and its `fig`
 * payload stay the layer's own, since readers write fields of them in place.
 */
function withSharedEmpties(source: SourceMetadata): SourceMetadata {
  const { fig } = source
  const rawNodeFields = sharedRecord(fig.rawNodeFields)
  const symbolOverrides = sharedList(fig.symbolOverrides)
  const componentPropAssignments = sharedList(fig.componentPropAssignments)
  const hiddenSlotAssignments = sharedList(fig.hiddenSlotAssignments)
  const derivedSymbolData = sharedList(fig.derivedSymbolData)
  const editedFields = sharedList(source.editedFields)
  const figChanged =
    rawNodeFields !== fig.rawNodeFields ||
    symbolOverrides !== fig.symbolOverrides ||
    componentPropAssignments !== fig.componentPropAssignments ||
    hiddenSlotAssignments !== fig.hiddenSlotAssignments ||
    derivedSymbolData !== fig.derivedSymbolData
  if (!figChanged && editedFields === source.editedFields) return source
  return {
    ...source,
    editedFields,
    fig: figChanged
      ? {
          ...fig,
          rawNodeFields,
          symbolOverrides,
          componentPropAssignments,
          hiddenSlotAssignments,
          derivedSymbolData
        }
      : fig
  }
}

/** The name a layer of `type` starts with: its type in words, as Figma names a new layer. */
export function defaultNodeName(type: NodeType): string {
  const words = type.toLowerCase().replaceAll('_', ' ')
  return words.charAt(0).toUpperCase() + words.slice(1)
}

export function createDefaultSourceMetadata(): SourceMetadata {
  return {
    format: null,
    id: null,
    orderKey: null,
    editedFields: sharedList<string>(undefined),
    fig: {
      rawSize: null,
      rawTransform: null,
      rawNodeFields: sharedRecord<unknown>(undefined),
      layout: null,
      symbolOverrides: sharedList<unknown>(undefined),
      componentPropAssignments: sharedList<unknown>(undefined),
      hiddenSlotAssignments: sharedList<unknown>(undefined),
      derivedSymbolData: sharedList<unknown>(undefined),
      derivedSymbolDataLayoutVersion: null,
      uniformScaleFactor: null
    }
  }
}

/**
 * Every SceneNode field. Nodes start with all of them, so setting any field later keeps the
 * shape every node shares; a key added after creation turns a JavaScriptCore object into a
 * slower, larger dictionary.
 */
type CompleteNodeFields = SceneNode & Record<keyof SceneNode, unknown>

/** Where Figma aligns a new node's strokes: centered on lines and vectors, outside text, else inside. */
export function defaultStrokeAlign(type: NodeType): SceneNode['strokeAlign'] {
  if (type === 'LINE' || type === 'VECTOR') return 'CENTER'
  return type === 'TEXT' ? 'OUTSIDE' : 'INSIDE'
}

/**
 * Weight and alignment a stroke added to `node` takes: its first stroke's, or what the node keeps
 * with none. Adding a stroke from the panel and from the plugin API both go through here.
 */
export function newStrokeGeometry(
  node: Pick<SceneNode, 'strokes' | 'strokeWeight' | 'strokeAlign'>
): Pick<SceneNode['strokes'][number], 'weight' | 'align'> {
  const first = node.strokes.at(0)
  return { weight: first?.weight ?? node.strokeWeight, align: first?.align ?? node.strokeAlign }
}

/** A new layer's fills: black on text, none elsewhere. */
function defaultFills(type: NodeType): SceneNode['fills'] {
  return type === 'TEXT'
    ? [{ type: 'SOLID', color: BLACK, opacity: 1, visible: true }]
    : sharedList<SceneNode['fills'][number]>(undefined)
}

const LIST_FIELDS = [
  'childIds',
  'strokes',
  'effects',
  'layoutGrids',
  'guides',
  'fillGeometry',
  'strokeGeometry',
  'textDecorationFills',
  'textParagraphs',
  'styleRuns',
  'fontVariations',
  'fontFeatures',
  'dashPattern',
  'connectorControlPoints',
  'gridTemplateColumns',
  'gridTemplateRows',
  'componentPropertyDefinitions',
  'componentPropertyReferences',
  'symbolLinks',
  'variantPropSpecs',
  'exportSettings',
  'pluginData',
  'pluginRelaunchData',
  'deletedFrom'
] as const satisfies readonly (keyof SceneNode)[]

const RECORD_FIELDS = [
  'componentPropertyAssignments',
  'componentPropertyValues',
  'boundVariables',
  'variableBindingScales',
  'variableAssignmentScales',
  'variableModes'
] as const satisfies readonly (keyof SceneNode)[]

const defaultNamesByType = new Map<NodeType, string>()

function defaultNameFor(type: NodeType): string {
  let name = defaultNamesByType.get(type)
  if (name === undefined) {
    name = defaultNodeName(type)
    defaultNamesByType.set(type, name)
  }
  return name
}

function defaultFields(
  type: NodeType,
  id: string,
  source: SourceMetadata,
  fills: SceneNode['fills'],
  instanceOverrides: SceneNode['instanceOverrides'],
  keyframeTracks: SceneNode['keyframeTracks'],
  motionPresets: SceneNode['motionPresets']
) {
  return {
    id,
    type,
    name: defaultNameFor(type),
    parentId: null,
    childIds: EMPTY_LIST,
    x: 0,
    y: 0,
    width: 100,
    height: 100,
    rotation: 0,
    skew: 0,
    source,
    derivedLayout: null,
    fills,
    strokes: EMPTY_LIST,
    effects: EMPTY_LIST,
    layoutGrids: EMPTY_LIST,
    guides: EMPTY_LIST,
    fillStyleId: null,
    strokeStyleId: null,
    textStyleId: null,
    effectStyleId: null,
    gridStyleId: null,
    sharedStyleType: null,
    opacity: 1,
    cornerRadius: 0,
    topLeftRadius: 0,
    topRightRadius: 0,
    bottomRightRadius: 0,
    bottomLeftRadius: 0,
    independentCorners: false,
    cornerSmoothing: 0,
    visible: true,
    locked: false,
    clipsContent: false,
    text: '',
    fontSize: 14,
    fontFamily: DEFAULT_FONT_FAMILY,
    fontWeight: 400,
    italic: false,
    fontStyle: null,
    textAlignHorizontal: 'LEFT',
    textDirection: 'AUTO',
    textLanguage: null,
    leadingTrim: 'NONE',
    lineHeight: null,
    letterSpacing: NO_LETTER_SPACING,
    layoutMode: 'NONE',
    layoutDirection: 'AUTO',
    layoutWrap: 'NO_WRAP',
    primaryAxisAlign: 'MIN',
    counterAxisAlign: 'MIN',
    primaryAxisSizing: 'FIXED',
    counterAxisSizing: 'FIXED',
    itemSpacing: 0,
    counterAxisSpacing: 0,
    paddingTop: 0,
    paddingRight: 0,
    paddingBottom: 0,
    paddingLeft: 0,
    blendMode: 'PASS_THROUGH',
    layoutPositioning: 'AUTO',
    layoutGrow: 0,
    layoutAlignSelf: 'AUTO',
    vectorNetwork: null,
    handleMirroring: 'NONE',
    fillGeometry: EMPTY_LIST,
    strokeGeometry: EMPTY_LIST,
    arcData: null,
    textAlignVertical: 'TOP',
    textAutoResize: 'NONE',
    textCase: 'ORIGINAL',
    textDecoration: 'NONE',
    textDecorationStyle: 'SOLID',
    textDecorationThickness: null,
    textDecorationFills: EMPTY_LIST,
    textDecorationSkipInk: true,
    textUnderlineOffset: null,
    maxLines: null,
    textParagraphs: EMPTY_LIST,
    listSpacing: 0,
    paragraphSpacing: 0,
    paragraphIndent: 0,
    hangingList: false,
    styleRuns: EMPTY_LIST,
    fontVariations: EMPTY_LIST,
    opticalSizeFromFontSize: true,
    fontFeatures: EMPTY_LIST,
    horizontalConstraint: 'MIN',
    verticalConstraint: 'MIN',
    strokeCap: 'NONE',
    strokeJoin: 'MITER',
    dashPattern: EMPTY_LIST,
    borderTopWeight: 0,
    borderRightWeight: 0,
    borderBottomWeight: 0,
    borderLeftWeight: 0,
    independentStrokeWeights: false,
    strokeWeight: DEFAULT_STROKE_WEIGHT,
    strokeAlign: defaultStrokeAlign(type),
    strokeMiterLimit: DEFAULT_STROKE_MITER_LIMIT,
    minWidth: null,
    maxWidth: null,
    minHeight: null,
    maxHeight: null,
    targetAspectRatio: null,
    relativeWidth: null,
    relativeHeight: null,
    connectorStart: null,
    connectorEnd: null,
    connectorLineType: 'ELBOWED',
    connectorStartCap: 'ROUND',
    connectorEndCap: 'ARROW_LINES',
    connectorControlPoints: EMPTY_LIST,
    connectorCurveHandles: null,
    connectorLabelPosition: null,
    isMask: false,
    maskType: 'ALPHA',
    maskIsOutline: false,
    gridTemplateColumns: EMPTY_LIST,
    gridTemplateRows: EMPTY_LIST,
    gridColumnGap: 0,
    gridRowGap: 0,
    gridPosition: null,
    counterAxisAlignContent: 'AUTO',
    itemReverseZIndex: false,
    strokesIncludedInLayout: false,
    shrinksPastPadding: false,
    expanded: true,
    textTruncation: 'DISABLED',
    autoRename: true,
    pointCount: 5,
    // Figma's: the golden-ratio star, whose inner points line up with its outer ones.
    starInnerRadius: (3 - Math.sqrt(5)) / 2,
    shapeWithTextType: 'SQUARE',
    slide: null,
    animation: null,
    keyframeTracks,
    timeline: null,
    motionPresets,
    shapeUserHeight: 0,
    shapeTruncates: false,
    componentId: null,
    instanceOverrides,
    componentPropertyDefinitions: EMPTY_LIST,
    componentPropertyReferences: EMPTY_LIST,
    componentPropertyAssignments: EMPTY_RECORD,
    componentPropertyValues: EMPTY_RECORD,
    componentKey: null,
    sourceLibraryKey: null,
    publishId: null,
    overrideKey: null,
    sharedSymbolVersion: null,
    publishedVersion: null,
    librarySource: null,
    libraryLayerId: null,
    isPublishable: false,
    isSymbolPublishable: false,
    isExposedInstance: false,
    symbolDescription: '',
    symbolLinks: EMPTY_LIST,
    variantPropSpecs: EMPTY_LIST,
    boundVariables: EMPTY_RECORD,
    variableBindingScales: EMPTY_RECORD,
    variableAssignmentScales: EMPTY_RECORD,
    componentScale: 1,
    variableModes: EMPTY_RECORD,
    exportSettings: EMPTY_LIST,
    status: null,
    pluginData: EMPTY_LIST,
    pluginRelaunchData: EMPTY_LIST,
    internalOnly: false,
    deletedFrom: EMPTY_LIST,
    flipX: false,
    flipY: false,
    textPicture: null,
    derivedTextGlyphs: null,
    derivedTextHeight: null,
    textPathData: null,
    textPathBox: null,
    booleanOperation: undefined
  } satisfies CompleteNodeFields
}

function applyOverrides(node: SceneNode, overrides: Partial<SceneNode>): void {
  const fields: Record<keyof SceneNode, unknown> = node
  for (const key of Object.keys(overrides) as (keyof SceneNode)[]) {
    const value = overrides[key]
    if (value !== undefined) fields[key] = value
  }
}

export function createDefaultNode(
  generateId: () => string,
  type: NodeType,
  overrides: Partial<SceneNode> = {}
): SceneNode {
  const source = overrides.source
    ? withSharedEmpties(overrides.source)
    : createDefaultSourceMetadata()
  const instanceOverrides =
    'instanceOverrides' in overrides
      ? (overrides.instanceOverrides as SceneNode['instanceOverrides'])
      : createInstanceOverrideState()
  const keyframeTracks =
    'keyframeTracks' in overrides ? (overrides.keyframeTracks as SceneNode['keyframeTracks']) : {}
  const motionPresets =
    'motionPresets' in overrides ? (overrides.motionPresets as SceneNode['motionPresets']) : []
  let fills: SceneNode['fills']
  if ('fills' in overrides) {
    const given = overrides.fills
    fills = given ? sharedList(given) : defaultFills(type)
  } else {
    fills = type === 'TEXT' ? defaultFills(type) : EMPTY_LIST
  }
  const node: SceneNode = defaultFields(
    type,
    generateId(),
    source,
    fills,
    instanceOverrides,
    keyframeTracks,
    motionPresets
  )
  const fields: Record<keyof SceneNode, unknown> = node
  applyOverrides(node, overrides)
  for (const field of LIST_FIELDS) {
    if (!(field in overrides)) continue
    const value = sharedList<unknown>(overrides[field])
    if (node[field] !== value) fields[field] = value
  }
  for (const field of RECORD_FIELDS) {
    if (!(field in overrides)) continue
    const value = sharedRecord<unknown>(overrides[field])
    if (node[field] !== value) fields[field] = value
  }
  node.fills = fills
  node.source = source
  return node
}

function hasAnyKey(record: object): boolean {
  for (const key in record) if (Object.hasOwn(record, key)) return true
  return false
}

/**
 * Turns a complete set of cloned node props (from `cloneNodeProps`) into a node without
 * copying the defaults over it: the props already hold every field, and only the shared empty
 * collections and metadata normalization a new node gets are applied.
 */
export function createNodeFromClonedProps(
  id: string,
  type: NodeType,
  props: Partial<SceneNode>
): SceneNode {
  const node = props as SceneNode
  node.id = id
  node.type = type
  node.parentId = null
  node.childIds = sharedEmptyList()
  for (const field of LIST_FIELDS) {
    if (field === 'childIds') continue
    const value: unknown = node[field]
    if (value === undefined || (Array.isArray(value) && value.length === 0)) {
      Reflect.set(node, field, sharedEmptyList())
    }
  }
  for (const field of RECORD_FIELDS) {
    const value: unknown = node[field]
    if (value === undefined || (typeof value === 'object' && value !== null && !hasAnyKey(value))) {
      Reflect.set(node, field, sharedEmptyRecord())
    }
  }
  const fills: unknown = node.fills
  if (fills === undefined || (Array.isArray(fills) && fills.length === 0)) {
    node.fills = node.type === 'TEXT' ? defaultFills(node.type) : sharedEmptyList()
  }
  node.source = withSharedEmpties(node.source)
  return node
}

/** Containers whose bounds follow their children and that set no coordinate space, as in Figma. */
export const FITTED_CONTAINER_TYPES: ReadonlySet<NodeType> = new Set<NodeType>([
  'GROUP',
  'BOOLEAN_OPERATION'
])

/** Layers whose stroke can take a weight per side, as Figma's `strokeTopWeight` and its siblings. */
export const SIDE_STROKE_TYPES: ReadonlySet<NodeType> = new Set<NodeType>([
  'RECTANGLE',
  'FRAME',
  'COMPONENT',
  'COMPONENT_SET',
  'INSTANCE',
  'SLIDE'
])

/** The kinds that hold layers of their own on the canvas: what a shadow or a clip encloses. */
export const LAYER_CONTAINER_TYPES: ReadonlySet<NodeType> = new Set<NodeType>([
  'FRAME',
  'GROUP',
  'SECTION',
  'COMPONENT',
  'COMPONENT_SET',
  'INSTANCE',
  'SLIDE',
  'SLIDE_ROW',
  'SLIDE_GRID'
])

export function isLayerContainer(node: Pick<SceneNode, 'type'>): boolean {
  return LAYER_CONTAINER_TYPES.has(node.type)
}

/** The kinds that clip their children when their clip content is on. */
export const CLIPPING_TYPES: ReadonlySet<NodeType> = new Set<NodeType>([
  'FRAME',
  'COMPONENT',
  'COMPONENT_SET',
  'INSTANCE',
  'SLIDE'
])

/**
 * Whether a layer clips its children: a frame, component, component set or instance with clip
 * content on. A section or group has no such setting in Figma and never clips, whatever an import
 * left in `clipsContent` (Figma desktop, live).
 */
export function clipsChildren(node: Pick<SceneNode, 'type' | 'clipsContent'>): boolean {
  return node.clipsContent && CLIPPING_TYPES.has(node.type)
}

export const CONTAINER_TYPES = new Set<NodeType>([
  'CANVAS',
  'FRAME',
  'GROUP',
  'BOOLEAN_OPERATION',
  'SECTION',
  'COMPONENT',
  'COMPONENT_SET',
  'INSTANCE',
  'SLIDE',
  'SLIDE_ROW',
  'SLIDE_GRID'
])
