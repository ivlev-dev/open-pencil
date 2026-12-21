/* eslint-disable max-lines -- lazy archive reader and page index share one reading contract */
import { guidString } from '#fig/document/guid'

import type { NodeChange } from '@open-pencil/kiwi/fig/codec'
import { deduplicateNodeChangePluginData } from '@open-pencil/kiwi/fig/parse'
import { decodeWhole } from '@open-pencil/kiwi/schema-runtime'

import { parseFigBuffer } from '../archive'
import {
  createDocumentComponentLoops,
  createIndexedOccurrenceInterpreter
} from '../instance-overrides/interpret'
import type { ComponentLoops } from '../instance-overrides/loops'
import {
  createReferenceGraph,
  loopReferences,
  type LoopReferences
} from '../instance-overrides/loops/references'
import type { InterpretInstanceOptions } from '../instance-overrides/occurrence/types'
import {
  bySavedPosition,
  createSourceIndex,
  idOf,
  isActiveRecord,
  parentIdOf,
  type InterpreterIndex,
  type SourceIndex
} from '../instance-overrides/source-index'
import { symbolOverridesOf } from '../instance-overrides/types'
import { isComponentSetRecord } from '../node-change/convert'
import {
  presetBackedBy,
  type KeyframeTrackRecords,
  type MotionPresetRecords
} from '../node-change/motion'
import { copyDetachedStyles, rememberDetachedStyle } from '../node-change/style/detached'
import {
  assetIdsByKey,
  createTextStyleLookup,
  referencedStyle,
  type TextStyleLookup
} from '../node-change/style/lookup'
import { applyFillStyleRef, applyStyleRefsToFields } from '../node-change/style/refs'
import { mergeVariableConsumptionMaps } from '../node-change/variable/bindings'
import {
  createBindingNormalizer,
  resolveDocumentBindingReferences,
  type BindingReferenceDiagnostic
} from './bindings/references'
import { indexComponentSetVariants } from './component/set-variants'
import { planComponentConstruction } from './components'
import { DecodedMap } from './decoded-map'
import {
  collectSceneDependencies,
  createSceneDocument,
  type SceneDependencyClosure,
  type SceneDocument
} from './dependency-closure'
import {
  cyclicHierarchy,
  inheritComponentPropertyDefinitions,
  inheritFromAncestors,
  linkedPropertyCopies
} from './property-inheritance'
import { savedSlotContent } from './slot-content'
import { STYLE_REFERENCE_FIELDS, vectorStyleTable } from './style-dependencies'
import { createDocumentVariables, type DocumentVariables } from './variables'

/** Indexed source document. Resources remain separate from scene occurrences. */
export function createDocumentReader(source: readonly NodeChange[], pageIds?: ReadonlySet<string>) {
  const records = wholeRecords(source)
  return createScopedReader(records, pageIds, liveStyleIds(records.records))
}

/**
 * The fields a record keeps when an archive is read: what indexing, the dependency closure's
 * walk, page listing, and resource lookup read. Every other field stays in the archive's bytes
 * until something needs the whole record, which most records of a design kit never are.
 */
export const RECORD_HEADER_FIELDS = [
  'guid',
  'parentIndex',
  'type',
  'phase',
  'name',
  'internalOnly',
  'key',
  'version',
  'styleType',
  'isSoftDeleted',
  'overrideKey',
  // Tells a motion preset's definition from a shader's, so a save keeps the presets layers apply.
  'codeObjectType',
  // A variant's copies of its set's properties are read for every variant a page links, which
  // would otherwise keep each variant's whole record decoded for the session.
  'componentPropDefs',
  'variantPropSpecs',
  // Component loops are found from headers at opening, before any record is decoded whole:
  // the instance's component, its overrides' targets and assigned values, and property defaults.
  'symbolData',
  'componentPropAssignments',
  'overriddenSymbolID'
] as const

/** Parse into exclusively owned records; callers never receive the mutable source index. */
export function createArchiveDocumentReader(
  bytes: ArrayBuffer,
  pageIds?: ReadonlySet<string>,
  options: { eagerRecords?: boolean } = {}
) {
  const parsed = parseFigBuffer(bytes, undefined, { NodeChange: RECORD_HEADER_FIELDS })
  const records = archiveRecords(parsed.nodeChanges, options.eagerRecords === true)
  return {
    figKiwiVersion: parsed.figKiwiVersion,
    figSchemaDeflated: parsed.figSchemaDeflated,
    kind: parsed.kind,
    reader: createScopedReader(records, pageIds, liveStyleIds(records.records)),
    blobs: parsed.blobs,
    images: parsed.images,
    /** The archive's record headers, which carry the identities patching numbers from. */
    records: parsed.nodeChanges
  }
}

/**
 * The styles a file lists as its own: every style record it has not deleted. They live on Figma's
 * internal canvas, which no page loads, so they open with the document whether or not a layer
 * uses them yet.
 */
function liveStyleIds(records: readonly NodeChange[]): string[] {
  return records.flatMap((record) =>
    record.styleType && !record.isSoftDeleted && record.guid ? [guidString(record.guid)] : []
  )
}

/** Whole records, prepared, by the record or header that stands for them. */
type WholeRecord = (record: NodeChange) => NodeChange

/**
 * What a reader reads records through: every live record, whole or as a header, one index
 * over them, and the whole records behind them, prepared as a document read whole prepares
 * every record.
 */
interface ReaderRecords {
  records: readonly NodeChange[]
  /** Serves the dependency closure, component planning, and pages. */
  index: SourceIndex
  bindingDiagnostics: BindingReferenceDiagnostic[]
  /** Whole records for one read of pages, each decoded at most once while it is held. */
  scope(): WholeRecord
  /** Whole records kept for the document: components the interpreter reads, and styles. */
  shared: WholeRecord
  /** Records from which a read could reach a component loop (none in most documents), and slot assigners. */
  loopReferences(): LoopReferences
  /**
   * Indexes whole records, for the interpreter that reads components on demand: the shared ones,
   * or those `whole` decodes, as a component loop repair reads them without keeping them.
   */
  interpreterIndex(whole?: WholeRecord): InterpreterIndex
  readonly variables: DocumentVariables
  readonly textStyle: TextStyleLookup
  /** Drops records decoded whole at opening and not consumed yet. */
  releaseEagerRecords(): void
}

/**
 * Gives a record the fields of the styles it names, as do its overrides, its text's ranges and its
 * vector's regions, whose style table entry may name a style without its paints. A style's own
 * record keeps its fields: Figma ignores the style references it carries, even one naming itself.
 */
function resolveStyleFields(
  styles: Parameters<typeof applyStyleRefsToFields>[0],
  node: NodeChange,
  assets: ReadonlyMap<string, string>
): void {
  if (node.styleType) return
  applyStyleRefsToFields(styles, node, assets)
  paintTextRangesFromFillStyles(styles, node, assets)
  for (const entry of vectorStyleTable(node)) applyStyleRefsToFields(styles, entry, assets)
  for (const record of [
    node,
    ...(node.textData?.styleOverrideTable ?? []),
    ...vectorStyleTable(node)
  ])
    detachDeletedStyles(styles, record, assets)
  for (const override of symbolOverridesOf(node)) resolveStyleFields(styles, override, assets)
}

/**
 * A layer whose style Figma deleted shows detached, as Figma shows it: it keeps the values the
 * style gave it, and a text the variables its style bound, without the reference. The archive
 * keeps the reference for a layer left as is.
 */
function detachDeletedStyles(
  styles: Parameters<typeof applyStyleRefsToFields>[0],
  record: NodeChange,
  assets: ReadonlyMap<string, string>
): void {
  for (const field of STYLE_REFERENCE_FIELDS) {
    const style = referencedStyle(styles, record[field], assets)
    if (!style?.isSoftDeleted) continue
    // Paints and effects carry their variables in the values they copied; text fields do not.
    if (field === 'styleIdForText')
      Object.assign(record, mergeVariableConsumptionMaps(record, style))
    rememberDetachedStyle(record, field, record[field])
    record[field] = undefined
  }
}

function paintTextRangesFromFillStyles(
  styles: Parameters<typeof applyFillStyleRef>[0],
  node: NodeChange,
  assets: ReadonlyMap<string, string>
): void {
  for (const range of node.textData?.styleOverrideTable ?? []) {
    applyFillStyleRef(styles, range, assets)
  }
}

function isResource(record: NodeChange): boolean {
  return record.type === 'VARIABLE' || record.type === 'VARIABLE_SET'
}

/** Records decoded whole up front, as clipboard fragments and in-memory documents are. */
function wholeRecords(source: readonly NodeChange[]): ReaderRecords {
  const bindingDiagnostics: BindingReferenceDiagnostic[] = []
  const records = resolveDocumentBindingReferences(source.filter(isActiveRecord), (diagnostic) =>
    bindingDiagnostics.push(diagnostic)
  )
  const index = createSourceIndex(records)
  inheritComponentPropertyDefinitions(records, index.sources)
  const assets = assetIdsByKey(records)
  for (const node of records) resolveStyleFields(index.sources, node, assets)
  const same: WholeRecord = (record) => record
  let references: LoopReferences | undefined
  const variables = createDocumentVariables(records)
  const textStyle = createTextStyleLookup(index.sources, assets)
  return {
    records,
    index,
    bindingDiagnostics,
    scope: () => same,
    shared: same,
    loopReferences: () => (references ??= loopReferences(index)),
    interpreterIndex: () => ({
      ...createSourceIndex(records.filter((record) => !isResource(record))),
      variables,
      textStyle
    }),
    variables,
    textStyle,
    releaseEagerRecords: () => undefined
  }
}

/**
 * A header's whole record, read again from the archive bytes, its plugin data deduplicated. A
 * header that lost those bytes, as a copy does, holds only its header fields, so it fails here
 * rather than read as a record without its contents.
 */
function decodeRecord(header: NodeChange): NodeChange {
  const record = decodeWhole(header) as NodeChange | undefined
  if (!record) throw new Error('Record header has no archive bytes to read it whole')
  if ((record.pluginData?.length ?? 0) > 1 || (record.pluginRelaunchData?.length ?? 0) > 1)
    deduplicateNodeChangePluginData([record])
  return record
}

/**
 * Records kept as headers, each decoded whole when a read needs it. Opening checks every
 * record's bindings, as a document read whole does, and keeps none of what it decodes; a whole
 * record is then prepared as that read prepares it: bindings resolved, property definitions
 * inherited from its ancestors, and style references applied.
 */
function archiveRecords(headers: readonly NodeChange[], _eager: boolean): ReaderRecords {
  const records = headers.filter(isActiveRecord)
  const index = createSourceIndex(records)
  const normalize = createBindingNormalizer(records)
  const assets = assetIdsByKey(records)
  const bindingDiagnostics: BindingReferenceDiagnostic[] = []
  /** Headers whose binding diagnostics were already collected from a decoded copy. */
  const normalizedHeaders = new WeakSet<NodeChange>()
  /** The record index without resources, built once for interpreters that decode on demand. */
  let recordIndex: SourceIndex | undefined
  const recordsIndex = (): SourceIndex => {
    if (recordIndex) return recordIndex
    const sources = new Map<string, NodeChange>()
    for (const [id, record] of index.sources) if (!isResource(record)) sources.set(id, record)
    const children = new Map<string, readonly NodeChange[]>()
    for (const [parentId, siblings] of index.children) {
      let kept: readonly NodeChange[] = siblings
      for (const sibling of siblings)
        if (isResource(sibling)) {
          kept = siblings.filter((child) => !isResource(child))
          break
        }
      if (kept.length > 0) children.set(parentId, kept)
    }
    recordIndex = { sources, children }
    return recordIndex
  }

  // Component loops are found from headers alone, and only when a read first reaches a
  // component: a document without loops pays nothing at opening, and no record is decoded just
  // to discover one.
  let found: LoopReferences | undefined
  const loopReferences = (): LoopReferences => {
    if (found) return found
    const references = createReferenceGraph((id) => {
      const header = index.sources.get(id)
      return header && parentIdOf(header)
    })
    for (const record of records) references.add(record)
    found = {
      reaching: references.reaching(),
      slotAssigners: references.slotAssigners()
    }
    // Only the component a header names is read from it after the reference graph is built.
    // The overrides and slot assignments it carried stay in its hidden bytes for a whole read.
    for (const record of records) {
      const symbolData = record.symbolData as
        | { symbolOverrides?: unknown; symbolID?: unknown; uniformScaleFactor?: unknown }
        | undefined
      if (symbolData?.symbolOverrides !== undefined)
        Reflect.deleteProperty(symbolData, 'symbolOverrides')
      if (record.componentPropAssignments !== undefined)
        Reflect.deleteProperty(record, 'componentPropAssignments')
      if (record.overriddenSymbolID !== undefined)
        Reflect.deleteProperty(record, 'overriddenSymbolID')
      // Only pages list by name and variants keep it for sets no load has built.
      if (record.type !== 'CANVAS' && record.type !== 'SYMBOL' && record.name !== undefined)
        Reflect.deleteProperty(record, 'name')
      // Header definitions answer which copies a variant has and whether a frame is a set.
      const definitions = record.componentPropDefs as
        | ReadonlyArray<{ id?: unknown; parentPropDefId?: unknown; type?: unknown }>
        | undefined
      if (definitions?.length)
        record.componentPropDefs = definitions.map((definition) => ({
          id: definition.id,
          parentPropDefId: definition.parentPropDefId,
          type: definition.type
        }))
    }
    return found
  }

  const kept = new Map<NodeChange, NodeChange>()
  /** Styles resolve against style records kept whole; other records only need their header. */
  const styles = new DecodedMap(index.sources, (header) =>
    header.styleType ? shared(header) : header
  )
  /** Records whose preparation is running: preparing an ancestor reaches them only in a cycle. */
  const preparing = new Set<NodeChange>()
  /** Records whose parent chain was walked and found acyclic. */
  const acyclic = new WeakSet<NodeChange>()
  // eslint-disable-next-line complexity -- preparation decodes, normalizes, and resolves one record's context
  const prepare = (header: NodeChange, whole: WholeRecord): NodeChange => {
    if (preparing.has(header)) throw cyclicHierarchy(header)
    preparing.add(header)
    try {
      const record = decodeRecord(header)
      const first = !normalizedHeaders.has(header)
      normalize(record, first ? (diagnostic) => bindingDiagnostics.push(diagnostic) : undefined)
      if (first) normalizedHeaders.add(header)
      const definitions = record.componentPropDefs as
        | ReadonlyArray<{ parentPropDefId?: unknown }>
        | undefined
      if (definitions?.some((definition) => definition.parentPropDefId)) {
        const chain: NodeChange[] = []
        let parent = index.sources.get(parentIdOf(header) ?? '')
        if (parent) {
          const seen = new Set<NodeChange>([header])
          while (parent) {
            if (seen.has(parent)) throw cyclicHierarchy(parent)
            seen.add(parent)
            chain.push(parent)
            parent = index.sources.get(parentIdOf(parent) ?? '')
          }
        }
        acyclic.add(header)
        for (const ancestor of chain) acyclic.add(ancestor)
        if (chain.length > 0) inheritFromAncestors(record, chain.map(whole))
      } else if (!acyclic.has(header)) {
        let parentId = parentIdOf(header)
        let parent = parentId === undefined ? undefined : index.sources.get(parentId)
        if (parent && !acyclic.has(parent)) {
          const path: NodeChange[] = []
          const seen = new Set<NodeChange>([header])
          while (parent) {
            if (seen.has(parent)) throw cyclicHierarchy(parent)
            if (acyclic.has(parent)) break
            seen.add(parent)
            path.push(parent)
            parentId = parentIdOf(parent)
            parent = parentId === undefined ? undefined : index.sources.get(parentId)
          }
          for (const node of path) acyclic.add(node)
        }
        acyclic.add(header)
      }
      resolveStyleFields(styles, record, assets)
      return record
    } finally {
      preparing.delete(header)
    }
  }
  const shared: WholeRecord = (header) => {
    let record = kept.get(header)
    if (!record) {
      record = prepare(header, shared)
      kept.set(header, record)
    }
    return record
  }
  const variables = createDocumentVariables(records, decodeRecord)
  const textStyle = createTextStyleLookup(styles, assets)
  const interpreterIndex = (decode: WholeRecord = shared): InterpreterIndex => {
    const { sources, children } = recordsIndex()
    const lists = new WeakMap<readonly NodeChange[], NodeChange[]>()
    return {
      variables,
      textStyle,
      sources: new DecodedMap(sources, decode),
      children: new DecodedMap(children, (list) => {
        let whole = lists.get(list)
        if (!whole) {
          whole = list.map(decode)
          lists.set(list, whole)
        }
        return whole
      })
    }
  }
  return {
    records,
    index,
    bindingDiagnostics,
    loopReferences,
    scope: () => {
      const decoded = new Map<NodeChange, NodeChange>()
      const whole: WholeRecord = (header) => {
        const record = kept.get(header) ?? decoded.get(header)
        if (record) return record
        const prepared = prepare(header, whole)
        decoded.set(header, prepared)
        return prepared
      }
      return whole
    },
    shared,
    interpreterIndex,
    variables,
    textStyle,
    releaseEagerRecords: () => undefined
  }
}

/**
 * Everything a scoped reader needs that does not depend on which pages are selected. Only
 * the page's own subset varies, so the whole-document work happens once per document.
 */
interface SharedReaderState {
  records: ReaderRecords
  sourceInterpreter: ReturnType<typeof createIndexedOccurrenceInterpreter>
  /** The document's component loops, which every read of its pages shares. */
  componentLoops: ComponentLoops
  /** Instances repaired out of their definitions so far, without looking for loops to find them. */
  droppedRecords: () => ReadonlySet<string>
  componentSetVariants: ReadonlyMap<string, readonly string[]>
  /** The records indexed for page reads, which read them for every page they select. */
  document: DocumentIndex
}

/** The document's records as every page read looks them up. */
interface DocumentIndex {
  scene: SceneDocument
  resources: readonly NodeChange[]
  /** Each record's GUID, by the record's position. */
  idAt: readonly (string | undefined)[]
  pages: readonly FigDocumentPage[]
  pageIds: ReadonlySet<string>
}

/** A page as the reader lists it, in saved order. */
export interface FigDocumentPage {
  id: string
  name: string
  position: string | null
  internalOnly: boolean
}

function indexDocument(records: ReaderRecords): DocumentIndex {
  const scene = createSceneDocument(records.records, records.index)
  const pages = scene.pages.toSorted(bySavedPosition).map((page): FigDocumentPage => {
    if (!page.guid) throw new Error('Page has no GUID')
    return {
      id: guidString(page.guid),
      name: page.name ?? '',
      position: page.parentIndex?.position ?? null,
      internalOnly: page.internalOnly === true
    }
  })
  return {
    scene,
    resources: records.records.filter(isResource),
    idAt: records.records.map((record) => record.guid && guidString(record.guid)),
    pages,
    pageIds: new Set(pages.map((page) => page.id))
  }
}

/** OpenPencil marks its sets in plugin data, which a header leaves out, so a candidate is read whole. */
function indexComponentSets(records: ReaderRecords): Map<string, string[]> {
  const wholeRecord = records.scope()
  return indexComponentSetVariants(
    records.index,
    (header) => isComponentSetRecord(header) || isComponentSetRecord(wholeRecord(header))
  )
}

function createSharedReaderState(records: ReaderRecords): SharedReaderState {
  let componentLoops: ComponentLoops | undefined
  let sourceInterpreter: SharedReaderState['sourceInterpreter'] | undefined
  let componentSetVariants: SharedReaderState['componentSetVariants'] | undefined
  let document: DocumentIndex | undefined
  const loops = (): ComponentLoops => {
    // A repair decodes the definitions it walks for itself, so pages nobody opened stay unread.
    componentLoops ??= createDocumentComponentLoops({
      order: records.index,
      references: () => records.loopReferences(),
      whole: () => records.interpreterIndex(records.scope())
    })
    return componentLoops
  }
  return {
    records,
    get componentLoops() {
      return loops()
    },
    droppedRecords: () => componentLoops?.dropped() ?? new Set(),
    get sourceInterpreter() {
      const componentLoops = loops()
      sourceInterpreter ??= createIndexedOccurrenceInterpreter({
        ...records.interpreterIndex(),
        componentLoops
      })
      return sourceInterpreter
    },
    get componentSetVariants() {
      componentSetVariants ??= indexComponentSets(records)
      return componentSetVariants
    },
    get document() {
      document ??= indexDocument(records)
      return document
    }
  }
}

/**
 * The selected records' source index, built from the document's already sorted index: every
 * page load would otherwise convert each selected record's GUID again and sort its siblings.
 */
function selectedSourceIndex(
  index: SourceIndex,
  changes: readonly NodeChange[],
  idAt: readonly (string | undefined)[],
  closure: SceneDependencyClosure,
  whole: WholeRecord
): SourceIndex {
  const sources = new Map<string, NodeChange>()
  const decoded = new WeakMap<NodeChange, NodeChange>()
  const parentIds = new Set<string>()
  for (let position = 0; position < changes.length; position++) {
    const change = changes[position]
    if (isResource(change)) continue
    if (change.type !== 'CANVAS') {
      const id = idAt[position]
      if (id === undefined || (!closure.contentIds.has(id) && !closure.ancestorIds.has(id)))
        continue
    }
    const record = whole(change)
    const recordId = idAt[position] ?? idOf(record)
    if (recordId === undefined) continue
    sources.set(recordId, record)
    decoded.set(change, record)
    const parentId = parentIdOf(change)
    if (parentId !== undefined) parentIds.add(parentId)
  }
  const children = new Map<string, NodeChange[]>()
  for (const parentId of parentIds) {
    const siblings = index.children.get(parentId)
    if (!siblings) continue
    let kept: NodeChange[] | undefined
    for (const sibling of siblings) {
      const record = decoded.get(sibling)
      if (record) (kept ??= []).push(record)
    }
    if (kept) children.set(parentId, kept)
  }
  return { sources, children }
}

function createScopedReader(
  source: ReaderRecords | SharedReaderState,
  pageIds: ReadonlySet<string> | undefined,
  rootIds: readonly string[] = []
) {
  const shared = 'sourceInterpreter' in source ? source : createSharedReaderState(source)
  const { records, index, bindingDiagnostics } = shared.records
  const changes = records
  const whole = shared.records.scope()
  const { scene, resources, idAt, pages, pageIds: knownPageIds } = shared.document
  const closure = collectSceneDependencies(scene, pageIds, whole, rootIds)
  // Deleted components are interpreted per instance; broken hierarchy is not recoverable.
  if (closure.missingIds.size)
    throw new Error(`Missing reachable sources: ${[...closure.missingIds].join(', ')}`)
  const selected = selectedSourceIndex(index, changes, idAt, closure, whole)
  const interpreter = createIndexedOccurrenceInterpreter({
    ...selected,
    variables: shared.records.variables,
    textStyle: shared.records.textStyle,
    // The page's records lack the definitions elsewhere that decide which instance a loop loses.
    componentLoops: shared.componentLoops
  })
  // Components the selected closure holds are already decoded whole for this read; reading them
  // through this scope keeps the decoding and preparation instead of doing it again from shared.
  const readComponent = (id: string, options?: InterpretInstanceOptions) =>
    selected.sources.has(id)
      ? interpreter.component(id, options)
      : shared.sourceInterpreter.component(id, options)
  let recordIds: ReadonlySet<string> | undefined
  let presetDefinitions: NodeChange[] | undefined
  return {
    selectPages(ids: ReadonlySet<string>) {
      return createScopedReader(shared, ids)
    },
    /** Components read with what they depend on, and no page's own content. */
    selectComponents(ids: readonly string[]) {
      return createScopedReader(shared, new Set(), ids)
    },
    get componentSetVariants(): ReadonlyMap<string, readonly string[]> {
      return shared.componentSetVariants
    },
    /** Instances a component loop repair left out, which never became layers. */
    droppedRecords: shared.droppedRecords,
    recordHeader(id: string): NodeChange | undefined {
      return index.sources.get(id)
    },
    /** A record's children's GUIDs, in saved order. */
    savedChildIds(id: string): string[] {
      return (index.children.get(id) ?? []).flatMap((child) => idOf(child) ?? [])
    },
    get sourceRecords() {
      const records = changes.map(whole)
      const copies = structuredClone(records)
      records.forEach((record, index) => copyDetachedStyles(record, copies[index]))
      return copies
    },
    /** Every live record's GUID, on every page, read or not. */
    get recordIds(): ReadonlySet<string> {
      recordIds ??= sourceIdSet(shared.records.index.sources)
      return recordIds
    },
    get documentRecord() {
      const document = changes.find((change) => change.type === 'DOCUMENT')
      return structuredClone(document && whole(document))
    },
    dependencyClosure: closure,
    pages,
    get resources() {
      return structuredClone(resources.map(whole))
    },
    /** Slot content frames on the internal canvas and the records below them, whole. */
    get slotContent() {
      return structuredClone(savedSlotContent(changes, whole))
    },
    bindingDiagnostics,
    releaseEagerRecords: () => shared.records.releaseEagerRecords(),
    /** A preset instance's record and the definition backing it, whole, by the instance's GUID. */
    motionPreset(id: string): MotionPresetRecords | undefined {
      const header = index.sources.get(id)
      if (header?.type !== 'ANIMATION_PRESET_INSTANCE') return undefined
      const instance = whole(header)
      presetDefinitions ??= changes.filter(
        (change) => change.type === 'CODE_COMPONENT' && change.codeObjectType === 'ANIMATION_PRESET'
      )
      const definition = presetDefinitions.find((record) => presetBackedBy(instance, whole(record)))
      return definition ? { instance, definition: whole(definition) } : undefined
    },
    /** A keyframe track's record and its keyframes', whole, by the track's GUID. */
    keyframeTrack(id: string): KeyframeTrackRecords | undefined {
      const header = index.sources.get(id)
      if (header?.type !== 'KEYFRAME_TRACK') return undefined
      const keyframes = (index.children.get(id) ?? []).filter((child) => child.type === 'KEYFRAME')
      return { track: whole(header), keyframes: keyframes.map(whole) }
    },
    /** A record's copies of its set's properties, each by its own id to the set property's. */
    propertyCopies(id: string): Map<string, string> {
      // Headers carry the saved definitions, links included, so no whole record is decoded.
      const header = index.sources.get(id)
      return header ? linkedPropertyCopies(header) : new Map()
    },
    readPage(id: string, options: InterpretInstanceOptions = {}) {
      if (!knownPageIds.has(id)) throw new Error(`Unknown page ${id}`)
      const page = interpreter.page(id, options)
      // A slot content frame is read through the instance assigning it, never as a layer.
      page.children = page.children.filter((child) => child.properties.isSlotContent !== true)
      return page
    },
    planComponents(
      roots: readonly ReturnType<typeof interpreter.page>[],
      options: InterpretInstanceOptions = {},
      isBuilt?: (id: string) => boolean
    ) {
      return planComponentConstruction(
        roots,
        (id) => readComponent(id, options),
        index.sources,
        isBuilt,
        (id) => closure.contentIds.has(id)
      )
    },
    readComponent
  }
}

/** A read-only set view over source-index keys, without materializing one string per record. */
function sourceIdSet(sources: ReadonlyMap<string, NodeChange>): ReadonlySet<string> {
  return {
    get size() {
      return sources.size
    },
    has(id: string) {
      return sources.has(id)
    },
    keys() {
      return sources.keys()
    },
    values() {
      return sources.keys()
    },
    entries() {
      const entries: [string, string][] = []
      for (const id of sources.keys()) entries.push([id, id])
      return entries[Symbol.iterator]()
    },
    [Symbol.iterator]() {
      return sources.keys()
    },
    forEach(
      callback: (value: string, key: string, set: ReadonlySet<string>) => void,
      thisArg?: unknown
    ) {
      for (const id of sources.keys()) callback.call(thisArg, id, id, this)
    }
  }
}
