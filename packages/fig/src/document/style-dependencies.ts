import { guidString } from '#fig/document/guid'

import type { NodeChange, StyleReference } from '@open-pencil/kiwi/fig/codec'

import { forEachOverrideRecord } from '../instance-overrides/types'

export const STYLE_REFERENCE_FIELDS = [
  'styleIdForFill',
  'styleIdForStrokeFill',
  'styleIdForText',
  'styleIdForEffect',
  'styleIdForGrid'
] as const

/** A vector's style table, whose region entries name a fill style as a record does. */
export function vectorStyleTable(node: NodeChange): NodeChange[] {
  const vectorData = node.vectorData as { styleOverrideTable?: NodeChange[] } | undefined
  return vectorData?.styleOverrideTable ?? []
}

/**
 * Include available style definitions, including references declared on override paths, by
 * ranges of text, and by a vector's regions.
 */
const NO_DEPENDENCIES: ReadonlySet<string> = new Set()

export function styleDependencies(
  node: NodeChange,
  resolve: (reference: StyleReference) => string | undefined,
  available: ReadonlySet<string>
): ReadonlySet<string> {
  let result: Set<string> | undefined
  const visit = (record: NodeChange): void => {
    for (const field of STYLE_REFERENCE_FIELDS) {
      const reference = record[field]
      if (!reference) continue
      const id = reference.guid ? guidString(reference.guid) : resolve(reference)
      if (id && available.has(id)) (result ??= new Set()).add(id)
    }
  }
  forEachOverrideRecord(node, (source) => {
    // Ranges of a text and regions of a vector name their styles in a style table, as the record
    // names its own.
    visit(source)
    for (const range of source.textData?.styleOverrideTable ?? []) visit(range)
    for (const region of vectorStyleTable(source)) visit(region)
  })
  return result ?? NO_DEPENDENCIES
}
