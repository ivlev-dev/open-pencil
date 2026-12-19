import type { SceneGraph } from '@open-pencil/scene-graph'

import type { PageKey } from '#core/canvas/renderer/page-key'
import type { RenderOverlays, SkiaRenderer } from '#core/canvas/renderer/skia'

function overlayHasEditState(overlays: RenderOverlays): boolean {
  return (
    overlays.editingTextId != null ||
    overlays.nodeEditState != null ||
    overlays.penState != null ||
    overlays.pencilState != null ||
    overlays.marquee != null ||
    overlays.rotationPreview != null ||
    overlays.guides?.preview != null ||
    overlays.guides?.redline != null
  )
}

function overlayHasPaintEdit(overlays: RenderOverlays): boolean {
  return (
    overlays.gradientEdit != null ||
    overlays.blurRampEdit != null ||
    overlays.meshEdit != null ||
    overlays.shaderEdit != null
  )
}

function overlayHasPlayback(r: SkiaRenderer, overlays: RenderOverlays): boolean {
  return (
    overlays.playing === true ||
    overlays.layerMotion != null ||
    overlays.motion != null ||
    overlays.moments != null ||
    r.chromeMotion != null
  )
}

/**
 * Whether the overlay draws something time-dependent, such as a flash, a pulse, a playing
 * timeline, or a live pen or vector edit, so skipping a frame with unchanged inputs would freeze
 * it. While any is active the frame draws and keeps no reusable input list.
 */
export function overlayAnimated(r: SkiaRenderer, overlays: RenderOverlays): boolean {
  return (
    r.profiler.hudVisible ||
    r.hasActiveFlashes ||
    overlayHasEditState(overlays) ||
    overlayHasPaintEdit(overlays) ||
    overlayHasPlayback(r, overlays)
  )
}

/**
 * What an overlay frame draws from, compared with the inputs of the last overlay frame: view
 * state, selection, graph versions, chrome fonts, and every overlay state. Objects are compared
 * by identity, since setters replace the overlay objects they change.
 */
function overlayDependencies(
  r: SkiaRenderer,
  graph: SceneGraph,
  selectedIds: ReadonlySet<string>,
  overlays: RenderOverlays,
  page: PageKey
): unknown[] {
  const guides = overlays.guides
  return [
    graph,
    r.pageId,
    page.sceneVersion,
    page.positionPreviewVersion,
    selectedIds,
    selectedIds.size,
    r.panX,
    r.panY,
    r.zoom,
    r.dpr,
    r.viewportWidth,
    r.viewportHeight,
    r.showRulers,
    r.sectionTitles,
    r.pageDotGrid,
    r.editHandles,
    r.stagedSlideId,
    r.fontGeneration,
    r.fontsLoaded,
    r.selectionTheme,
    r.rulerTheme,
    r.documentColorSpace,
    r.pageColor,
    r.chromeFonts.text,
    r.chromeFonts.label,
    r.chromeFonts.size,
    r.chromeFonts.value,
    r.chromeFonts.sectionTitle,
    r.chromeFonts.componentLabel,
    r.chromeFonts.hud,
    r.overlayObstacles,
    overlays.playing,
    overlays.playIslands,
    overlays.layerMotion,
    overlays.motion,
    overlays.moments,
    overlays.hoveredNodeId,
    overlays.showPixelGrid,
    overlays.showGuides,
    overlays.showSizeLabels,
    overlays.gradientEdit,
    overlays.blurRampEdit,
    overlays.shaderEdit,
    overlays.meshEdit,
    overlays.transforming,
    overlays.measurementMode,
    overlays.editingTextId,
    overlays.renamingLabelId,
    overlays.textEditor,
    overlays.marquee,
    overlays.snapGuides,
    guides,
    guides?.preview,
    guides?.hovered,
    guides?.selected,
    guides?.redline,
    overlays.rotationPreview,
    overlays.dropTargetId,
    overlays.layoutInsertIndicator,
    overlays.autoLayoutHover,
    overlays.shapeHandleHover,
    overlays.connectorTarget,
    overlays.penState,
    overlays.pencilState,
    overlays.nodeEditState,
    overlays.presenceCursors,
    overlays.designIssues,
    overlays.textMatches,
    overlays.codeFocusNodeId,
    overlays.scaleTool
  ]
}

function sameDependency(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true
  if (a instanceof Set && b instanceof Set && a.size === b.size) {
    for (const value of a) if (!b.has(value)) return false
    return true
  }
  return false
}

function sameDependencies(previous: readonly unknown[] | null, next: readonly unknown[]): boolean {
  if (!previous || previous.length !== next.length) return false
  for (let i = 0; i < next.length; i++) {
    if (!sameDependency(previous[i], next[i])) return false
  }
  return true
}

export interface OverlayFramePlan {
  /** Leave the overlay surface as it is. */
  skip: boolean
  /** Inputs to remember once the frame draws; null for an animated frame that must draw again. */
  keep: readonly unknown[] | null
}

export function planOverlayFrame(
  r: SkiaRenderer,
  graph: SceneGraph,
  selectedIds: ReadonlySet<string>,
  overlays: RenderOverlays,
  page: PageKey
): OverlayFramePlan {
  const animated = overlayAnimated(r, overlays)
  const deps = overlayDependencies(r, graph, selectedIds, overlays, page)
  if (!animated && sameDependencies(r.overlayDependencies, deps)) return { skip: true, keep: null }
  return { skip: false, keep: animated ? null : deps }
}
