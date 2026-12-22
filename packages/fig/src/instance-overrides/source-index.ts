import { guidString } from '#fig/document/guid'
import { createDocumentVariables, type DocumentVariables } from '#fig/document/variables'

import type { GUID } from '@open-pencil/kiwi/fig'
import type { NodeChange } from '@open-pencil/kiwi/fig/codec'
import { isUnsetGuid } from '@open-pencil/kiwi/fig/guid'
import { compareOrderKeys } from '@open-pencil/scene-graph/order-keys'

import {
  assetIdsByKey,
  createTextStyleLookup,
  type TextStyleLookup
} from '../node-change/style/lookup'
import type { ComponentLoops } from './loops'
import { findWithinBoundary, type TreeShape } from './tree'

/** Archive records indexed by GUID, with children in saved order. */
export interface SourceIndex {
  readonly sources: ReadonlyMap<string, NodeChange>
  readonly children: ReadonlyMap<string, readonly NodeChange[]>
}

export interface InterpreterIndex extends SourceIndex {
  readonly variables: DocumentVariables
  readonly textStyle: TextStyleLookup
  /**
   * The document's component loops, for an index over part of a document: which instance a
   * loop loses depends on the whole document's layer order.
   */
  readonly componentLoops?: ComponentLoops
}

/** A record's archive identity, or undefined for the rare record without a GUID. */
export function idOf(record: NodeChange): string | undefined {
  return record.guid ? guidString(record.guid) : undefined
}

export function isActiveRecord(record: NodeChange): boolean {
  return record.phase !== 'REMOVED'
}

export function parentIdOf(record: NodeChange): string | undefined {
  return record.parentIndex?.guid ? guidString(record.parentIndex.guid) : undefined
}

/** Records by identity, without the child ordering the full index also builds. */
export function indexRecords(changes: readonly NodeChange[]): Map<string, NodeChange> {
  const sources = new Map<string, NodeChange>()
  for (const change of changes) {
    const id = idOf(change)
    if (id !== undefined) sources.set(id, change)
  }
  return sources
}

/** Saved sibling order: the fractional position string, compared as text. */
export function bySavedPosition(a: NodeChange, b: NodeChange): number {
  return compareOrderKeys(a.parentIndex?.position ?? '', b.parentIndex?.position ?? '')
}

export function createSourceIndex(changes: readonly NodeChange[]): SourceIndex {
  const sources = new Map<string, NodeChange>()
  const children = new Map<string, NodeChange[]>()
  for (const change of changes) {
    const guid = change.guid
    if (!guid) continue
    const id = guidString(guid)
    const previous = sources.size
    sources.set(id, change)
    if (sources.size === previous) throw new Error(`Duplicate source node ${id}`)
    const parentGuid = change.parentIndex?.guid
    if (!parentGuid) continue
    const parentId = guidString(parentGuid)
    const siblings = children.get(parentId)
    if (siblings) siblings.push(change)
    else children.set(parentId, [change])
  }
  for (const siblings of children.values()) {
    if (siblings.length <= 1) continue
    siblings.sort((a, b) => {
      const left = a.parentIndex?.position ?? ''
      const right = b.parentIndex?.position ?? ''
      if (left === right) return 0
      return left < right ? -1 : 1
    })
  }
  return { sources, children }
}

export function createInterpreterIndex(changes: readonly NodeChange[]): InterpreterIndex {
  const activeRecords = changes.filter(isActiveRecord)
  const index = createSourceIndex(activeRecords)
  return {
    ...index,
    variables: createDocumentVariables(activeRecords),
    textStyle: createTextStyleLookup(index.sources, assetIdsByKey(activeRecords))
  }
}

/** A read-only set view over a map's keys, without materializing one entry per key. */
export function sourceIdSet(sources: ReadonlyMap<string, unknown>): ReadonlySet<string> {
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

export function sameGuid(left: GUID | undefined, right: GUID): boolean {
  return left?.sessionID === right.sessionID && left.localID === right.localID
}

export function readOverrideKey(value: unknown): GUID | undefined {
  if (!value || typeof value !== 'object' || !('sessionID' in value) || !('localID' in value))
    return undefined
  if (typeof value.sessionID !== 'number' || typeof value.localID !== 'number') return undefined
  const key = { sessionID: value.sessionID, localID: value.localID }
  // Layers without an override key share the unset GUID, so it identifies none of them.
  return isUnsetGuid(key) ? undefined : key
}

/** A path segment addresses a record by GUID or by its stable override key. */
export function recordMatches(record: NodeChange, guid: GUID): boolean {
  return sameGuid(record.guid, guid) || sameGuid(readOverrideKey(record.overrideKey), guid)
}

export interface StaticMatch {
  count: number
  /** The single matching record, when exactly one exists. */
  record?: NodeChange
  /** The direct child whose subtree holds that record. */
  topChild?: NodeChange
}

/** Source records as a tree: children by saved order, instances as boundaries. */
export function recordTree({ children }: SourceIndex): TreeShape<NodeChange> {
  return {
    childrenOf: (record) => children.get(idOf(record) ?? '') ?? [],
    isInstance: (record) => record.symbolData?.symbolID !== undefined
  }
}

/**
 * Find a segment among a record's static descendants, searching through ordinary
 * containers but never into an instance.
 */
export function findStaticSegment(index: SourceIndex, parentId: string, guid: GUID): StaticMatch {
  const { count, match, top } = findWithinBoundary(
    index.children.get(parentId) ?? [],
    recordTree(index),
    (record) => recordMatches(record, guid)
  )
  return { count, record: match, topChild: top }
}

/** Whether a path resolves in a component's own source tree, following raw instance links. */
export function resolvesInSourceComponent(
  index: SourceIndex,
  componentId: GUID,
  path: readonly GUID[]
): boolean {
  let sourceId = guidString(componentId)
  for (const [position, segment] of path.entries()) {
    const source = index.sources.get(sourceId)
    if (!source) return false
    if (position === 0 && recordMatches(source, segment)) continue
    const { record } = findStaticSegment(index, sourceId, segment)
    if (!record) return false
    if (position === path.length - 1) return true
    if (!record.symbolData?.symbolID) return false
    sourceId = guidString(record.symbolData.symbolID)
  }
  return false
}

/** The nearest component holding a record, the record included. */
export function definitionOf({ sources }: SourceIndex, id: string): string | undefined {
  const seen = new Set<string>()
  for (let current: string | undefined = id; current !== undefined && !seen.has(current);) {
    seen.add(current)
    const record = sources.get(current)
    if (!record) return undefined
    if (record.type === 'SYMBOL') return current
    current = parentIdOf(record)
  }
  return undefined
}

/** Follow raw symbol references to the component definition an instance ultimately expands. */
export function terminalComponent(index: SourceIndex, id: string): string {
  let current = id
  const seen = new Set<string>()
  while (!seen.has(current)) {
    seen.add(current)
    const record = index.sources.get(current)
    if (record?.type !== 'INSTANCE' || !record.symbolData?.symbolID) return current
    current = guidString(record.symbolData.symbolID)
  }
  return current
}
