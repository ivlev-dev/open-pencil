import { guidString } from '#fig/document/guid'
import { forEachOverrideRecord, symbolOverridesOf } from '#fig/instance-overrides/types'

import type { AssetRef, CodeComponentId, NodeChange } from '@open-pencil/kiwi/fig/codec'

import { vectorStyleTable } from '../style-dependencies'

interface ShaderPaint {
  type?: string
  customEffectId?: CodeComponentId
}

/**
 * Visit every shader paint and effect a record names: its own, its text decorations', its
 * overrides', and those its text ranges and vector regions name in their style tables.
 */
function visitPaintList(
  paints: readonly ShaderPaint[] | undefined,
  visit: (paint: ShaderPaint) => void
): void {
  if (!paints?.length) return
  for (const paint of paints) {
    if (paint.type === 'CUSTOM' && paint.customEffectId) visit(paint)
  }
}

function visitRecordShaderPaints(record: NodeChange, visit: (paint: ShaderPaint) => void): void {
  visitPaintList(record.fillPaints, visit)
  visitPaintList(record.strokePaints, visit)
  visitPaintList(record.textDecorationFillPaints, visit)
  visitPaintList(record.effects, visit)
}

function forEachShaderPaint(node: NodeChange, visit: (paint: ShaderPaint) => void): void {
  forEachOverrideRecord(node, (source) => {
    visitRecordShaderPaints(source, visit)
    for (const range of source.textData?.styleOverrideTable ?? [])
      visitRecordShaderPaints(range, visit)
    for (const region of vectorStyleTable(source)) visitRecordShaderPaints(region, visit)
  })
}

const NO_DEPENDENCIES: ReadonlySet<string> = new Set()

/** Include the shader definitions a record's shader paints and effects name. */
export function shaderDependencies(
  node: NodeChange,
  resolve: (reference: CodeComponentId) => string | undefined,
  available: ReadonlySet<string>
): ReadonlySet<string> {
  if (
    !node.fillPaints?.length &&
    !node.strokePaints?.length &&
    !node.textDecorationFillPaints?.length &&
    !node.effects?.length &&
    symbolOverridesOf(node).length === 0 &&
    !node.textData?.styleOverrideTable?.length &&
    vectorStyleTable(node).length === 0
  )
    return NO_DEPENDENCIES
  let result: Set<string> | undefined
  forEachShaderPaint(node, (paint) => {
    const id = paint.customEffectId ? resolve(paint.customEffectId) : undefined
    if (id && available.has(id)) (result ??= new Set()).add(id)
  })
  return result ?? NO_DEPENDENCIES
}

/**
 * Leave out the shader definitions a destination already holds, since one key and version names
 * one definition in a file. A paint that named a left-out definition by its GUID names it by key
 * and version instead, which finds the destination's definition.
 */
export function withoutHeldShaderDefinitions(
  changes: NodeChange[],
  holds: (asset: AssetRef) => boolean
): NodeChange[] {
  const dropped = new Map<string, AssetRef>()
  for (const change of changes) {
    if (change.type !== 'CODE_COMPONENT' || !change.guid || typeof change.key !== 'string') continue
    const asset: AssetRef = {
      key: change.key,
      ...(typeof change.version === 'string' ? { version: change.version } : {})
    }
    if (holds(asset)) dropped.set(guidString(change.guid), asset)
  }
  if (dropped.size === 0) return changes
  for (const change of changes) {
    forEachShaderPaint(change, (paint) => {
      const guid = paint.customEffectId?.guid
      const asset = guid ? dropped.get(guidString(guid)) : undefined
      if (asset) paint.customEffectId = { assetRef: { ...asset } }
    })
  }
  return changes.filter((change) => !change.guid || !dropped.has(guidString(change.guid)))
}
