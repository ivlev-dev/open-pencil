/* eslint-disable complexity, guard-for-in -- change maps are plain own-property records */
import { isEqual } from 'es-toolkit/predicate'

import { TEXT_SHAPING_FIELDS, TEXT_LAYOUT_FIELDS } from '../fields/text'
import type { SceneNode } from '../types'

/**
 * Invalidate cached Skia textPicture (Paragraph snapshot). Includes width/height
 * because wrapping/layout depends on the box.
 */
export const TEXT_PICTURE_KEYS: ReadonlySet<string> = new Set([
  ...TEXT_SHAPING_FIELDS,
  'textDecoration',
  'fills',
  'width',
  'height'
])

export const GLYPH_AFFECTING_KEYS: ReadonlySet<string> = new Set(TEXT_SHAPING_FIELDS)

/** Layout keys that invalidate glyph placement when changed. */
const TEXT_LAYOUT_KEYS: ReadonlySet<string> = new Set(TEXT_LAYOUT_FIELDS)

function equalValue(current: unknown, next: unknown): boolean {
  if (Object.is(current, next)) return true
  return (
    current !== null &&
    next !== null &&
    typeof current === 'object' &&
    typeof next === 'object' &&
    isEqual(current, next)
  )
}

/** Changes that can invalidate any cached text: shaping, layout, or the picture itself. */
const TEXT_INVALIDATION_KEYS: ReadonlySet<string> = new Set([
  ...TEXT_PICTURE_KEYS,
  ...GLYPH_AFFECTING_KEYS,
  ...TEXT_LAYOUT_FIELDS
])

/**
 * Shared by SceneGraph.updateNode and updateNodePreview (drag hot path) so the
 * two invalidation rules cannot drift. Glyphs are kept when the caller
 * replaces them in the same update (resize supplies scaled copies).
 */
export function textCacheInvalidationChanges(
  node: SceneNode,
  changes: Partial<SceneNode>
): Partial<SceneNode> {
  if (
    node.textPicture === null &&
    node.derivedTextGlyphs === null &&
    node.textPathData === null &&
    node.derivedLayout === null
  )
    return {}
  let pictureChanged = false
  let glyphsInvalidated = false
  let placesPath = false
  for (const key in changes) {
    if (key === 'textPathBox') {
      if (changes.textPathBox && !equalValue(node.textPathBox, changes.textPathBox))
        placesPath = true
      continue
    }
    if (!TEXT_INVALIDATION_KEYS.has(key)) continue
    if (equalValue(node[key as keyof SceneNode], changes[key as keyof SceneNode])) continue
    if (TEXT_PICTURE_KEYS.has(key)) pictureChanged = true
    if (GLYPH_AFFECTING_KEYS.has(key) || TEXT_LAYOUT_KEYS.has(key)) {
      glyphsInvalidated = true
    }
  }
  if (!glyphsInvalidated && (!pictureChanged || !node.textPicture)) return {}
  const invalidated: Partial<SceneNode> = {}
  if (node.textPicture && pictureChanged) invalidated.textPicture = null
  if (glyphsInvalidated && !('derivedLayout' in changes)) invalidated.derivedLayout = null
  if (glyphsInvalidated && !changes.derivedTextGlyphs) {
    // Path-text resize supplies transformed glyphs through the resize workflow. A raw box
    // preview keeps them until that workflow commits or an actual shaping edit occurs.
    let onlyPathBoxResize = false
    if (node.textPathData) {
      onlyPathBoxResize = true
      for (const key in changes) {
        if (key === 'width' || key === 'height') continue
        if (equalValue(node[key as keyof SceneNode], changes[key as keyof SceneNode])) continue
        onlyPathBoxResize = false
        break
      }
    }
    if (node.derivedTextGlyphs && !onlyPathBoxResize) {
      invalidated.derivedTextGlyphs = null
    }
    if (node.textPathData && !onlyPathBoxResize && !placesPath) {
      invalidated.textPathData = null
    }
  }
  return invalidated
}
