import type { SceneNode } from '@open-pencil/scene-graph'
import { textLanguageAt, textVerticalOffset } from '@open-pencil/scene-graph/text'

import { DEFAULT_FONT_FAMILY } from '#core/constants'
import { shownCharacters, shownText } from '#core/text/case'
import { fontManager } from '#core/text/font/manager'
import { textFontFace } from '#core/text/requirements/collect'
import {
  fontCoverageDemand,
  fontFaceDemand,
  fontRemoteCoverageDemand,
  fontResolver,
  missingGlyphOccurrences,
  missingGlyphsByScript
} from '#core/text/resolver'

import { buildParagraph } from './layout/build'
import { resolveParagraphLayoutWidth } from './paragraph'
import { withPreparedText } from './preparation'
import type { FontReadinessRenderer, TextRenderer } from './renderer'

function demandFace(
  r: FontReadinessRenderer,
  node: SceneNode,
  family: string,
  style: string
): boolean {
  if (fontManager.isStyleLoaded(family, style)) return true
  const demand = fontFaceDemand(family, style, node.text)
  r.trackFontDemand?.(node, demand.key)
  void fontResolver.demandForNode(demand, node.id, r.onFontResolutionSettled)
  return false
}

function requiredNodeFaces(node: SceneNode): Array<{ family: string; style: string }> {
  const baseFamily = node.fontFamily || DEFAULT_FONT_FAMILY
  const faces = new Map<string, { family: string; style: string }>()
  const add = (family: string, style: string) => faces.set(`${family}\0${style}`, { family, style })
  add(baseFamily, textFontFace(node).style)
  for (const run of node.styleRuns) {
    add(run.style.fontFamily ?? baseFamily, textFontFace(node, run.style).style)
  }
  return Array.from(faces.values())
}

function transformedSourceOffsets(node: SceneNode): number[] {
  return shownCharacters(node).map((shown) => shown.sourceIndex)
}

export type NodeFontReadiness = 'ready' | 'substituted' | 'pending' | 'exhausted'

function requiredFacesReadiness(r: FontReadinessRenderer, node: SceneNode): NodeFontReadiness {
  let pending = false
  let exhausted = false
  for (const { family, style } of requiredNodeFaces(node)) {
    if (fontManager.isStyleLoaded(family, style)) continue
    // A face a load found nowhere draws in another face of the family, or the substitute.
    if (fontManager.isFaceMissing(family, style)) {
      if (!fontManager.isLoaded(family)) exhausted = true
      continue
    }
    const demand = fontFaceDemand(family, style, node.text)
    const state = fontResolver.state(demand).state
    demandFace(r, node, family, style)
    if (state === 'failed' || state === 'exhausted') {
      // A missing face is drawn in another loaded face of the family, as Figma draws it, and
      // reported missing; the text stays visible when an exact face (Italic) is unavailable.
      if (fontManager.isLoaded(family)) continue
      exhausted = true
    } else {
      pending = true
    }
  }
  if (pending) return 'pending'
  if (exhausted && fontManager.isStyleLoaded(DEFAULT_FONT_FAMILY, 'Regular')) return 'substituted'
  return exhausted ? 'exhausted' : 'ready'
}

function demandRemoteCoverage(r: TextRenderer, node: SceneNode, characters: string[]): boolean {
  for (const { family, style } of requiredNodeFaces(node)) {
    if (!fontManager.remoteStyleNeedsCoverage(family, style, characters)) continue
    const demand = fontRemoteCoverageDemand(family, style, characters)
    const state = fontResolver.state(demand).state
    if (state === 'idle') {
      r.trackFontDemand?.(node, demand.key)
      void fontResolver.demandForNode(demand, node.id, r.onFontResolutionSettled)
      return true
    }
    if (state === 'loading') return true
    if (state === 'loaded') fontResolver.exhaust(demand)
  }
  return false
}

function observedGlyphReadiness(r: TextRenderer, node: SceneNode): NodeFontReadiness {
  if (
    r.fontProvider &&
    r.textPreparationCache?.hasGlyphCoverage(node, fontManager.generation(), r.fontProvider)
  )
    return 'ready'

  const missingOccurrences = withPreparedText(
    r,
    node,
    'coverage',
    () => buildParagraph(r, node),
    (prepared) => {
      if (!prepared.missingGlyphs) {
        const layoutWidth = resolveParagraphLayoutWidth(node)
        prepared.paragraph.layout(layoutWidth)
        const height = prepared.paragraph.getHeight()
        r.textPreparationCache?.noteMeasuredSize(node, layoutWidth, {
          width: Math.ceil(prepared.paragraph.getLongestLine()),
          height: Math.ceil(height)
        })
        const first = prepared.paragraph.getLineMetrics().at(0)
        if (first) {
          r.textPreparationCache?.noteBaseline(
            node,
            textBoxKey(node),
            first.baseline + textVerticalOffset(node, height)
          )
        }
        prepared.missingGlyphs = missingGlyphOccurrences(
          shownText(node),
          prepared.paragraph.getShapedLines(),
          transformedSourceOffsets(node)
        )
      }
      return prepared.missingGlyphs
    }
  )
  if (missingOccurrences.length === 0) {
    r.textPreparationCache?.recordGlyphCoverage(node, 'coverage')
    return 'ready'
  }

  const charactersByScript = missingGlyphsByScript(missingOccurrences, (offset) =>
    textLanguageAt(node, offset)
  )

  let pending = false
  let exhausted = charactersByScript.size === 0
  for (const [script, characters] of charactersByScript) {
    if (demandRemoteCoverage(r, node, characters)) {
      pending = true
      continue
    }

    const demand = fontCoverageDemand(script, characters)
    const state = fontResolver.state(demand).state
    if (state === 'loaded') {
      fontResolver.exhaust(demand)
      exhausted = true
      continue
    }
    if (state === 'exhausted' || state === 'failed') {
      exhausted = true
      continue
    }
    pending = true
    if (state === 'idle') {
      r.trackFontDemand?.(node, demand.key)
      void fontResolver.demandForNode(demand, node.id, r.onFontResolutionSettled)
    }
  }
  if (pending) return 'pending'
  // Once no fallback is left for a character, the text draws with the fonts it has, the font's
  // missing-glyph box standing in for that character, rather than not at all.
  return exhausted ? 'substituted' : 'ready'
}

function canObserveGlyphCoverage(r: FontReadinessRenderer): r is TextRenderer {
  return r.ck !== undefined && r.fontProvider != null && r.fontsLoaded !== undefined
}

export function nodeFontReadiness(r: FontReadinessRenderer, node: SceneNode): NodeFontReadiness {
  if (node.type !== 'TEXT') return 'ready'
  const faces = requiredFacesReadiness(r, node)
  if (faces === 'pending' || faces === 'exhausted') return faces
  if (!node.text || !canObserveGlyphCoverage(r)) return faces
  const glyphs = observedGlyphReadiness(r, node)
  // Substituted text still needs script fallbacks (for example CJK) for glyphs the substitute
  // lacks, but stays visible when none can be found.
  if (faces === 'substituted') return glyphs === 'pending' ? 'pending' : 'substituted'
  return glyphs
}

export function isNodeFontLoaded(r: FontReadinessRenderer, node: SceneNode): boolean {
  const readiness = nodeFontReadiness(r, node)
  return readiness === 'ready' || readiness === 'substituted'
}

export function textBoxKey(node: SceneNode): string {
  return `${node.width}:${node.height}:${node.textAlignVertical}`
}
