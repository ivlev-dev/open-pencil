import type { Fill, SceneNode } from '@open-pencil/scene-graph'
import { isGradientFill } from '@open-pencil/scene-graph/gradient'
import { hasTextList } from '@open-pencil/scene-graph/text'

export function savedTextEligibility(node: SceneNode): boolean {
  // Glyphs without a character are list markers in a list, and unknown text otherwise.
  const charactersKnown = hasTextList(node)
    ? !!node.derivedTextGlyphs?.some((glyph) => glyph.firstCharacter !== undefined)
    : !!node.derivedTextGlyphs?.every((glyph) => glyph.firstCharacter !== undefined)
  return (
    node.styleRuns.length === 0 ||
    (node.fills.filter((paint) => paint.visible).length === 1 &&
      charactersKnown &&
      node.styleRuns.every(
        (run) =>
          !run.style.fills ||
          run.style.fills.every(
            (paint) => paint.type === 'SOLID' && (!paint.blendMode || paint.blendMode === 'NORMAL')
          )
      ))
  )
}

/** Solid and gradient fills paint saved glyph outlines as they paint shapes; images do not. */
function paintsSavedGlyphs(fill: Fill): boolean {
  return fill.type === 'SOLID' || isGradientFill(fill.type)
}

export function canDrawSavedText(node: SceneNode, fill?: Fill): boolean {
  if (fill && !paintsSavedGlyphs(fill)) return false
  return savedTextEligibility(node)
}

/**
 * Whether the text is drawn from its saved glyphs whatever fills it has: every visible fill
 * draws them, or it has none. The emoji among them are then drawn once, apart from the fills.
 */
export function drawsSavedText(node: SceneNode): boolean {
  return (
    (node.derivedTextGlyphs?.length ?? 0) > 0 &&
    node.fills.every((fill) => !fill.visible || paintsSavedGlyphs(fill)) &&
    savedTextEligibility(node)
  )
}
