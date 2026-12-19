import { uniqBy } from 'es-toolkit'

import type { Font, TypefaceFontProvider } from '@open-pencil/canvaskit'
import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { CONNECTOR_LABEL_FONT } from '@open-pencil/scene-graph/connectors'
import { FIGJAM_TYPEFACES } from '@open-pencil/scene-graph/figjam'
import { faceLoadKey } from '@open-pencil/scene-graph/font-style'
import { STICKY_FONT_FAMILY, STICKY_FONT_WEIGHT } from '@open-pencil/scene-graph/generated'

import { graphLayoutVersion, graphVersion } from '#core/canvas/renderer/graph-version'
import type { SkiaRenderer } from '#core/canvas/renderer/skia'
import type { NodeFontReadiness } from '#core/canvas/text'
import {
  COMPONENT_LABEL_FONT_SIZE,
  DEFAULT_FONT_FAMILY,
  DEFAULT_FONT_SIZE,
  HUD_FONT_SIZE,
  LABEL_FONT_SIZE,
  SECTION_TITLE_FONT_FAMILY,
  SECTION_TITLE_FONT_SIZE,
  SECTION_TITLE_FONT_URL,
  SIZE_FONT_SIZE,
  VALUE_FONT_SIZE
} from '#core/constants'
import { withTextBaselineMeasurer, withTextMeasurer } from '#core/layout/text/measurement'
import { EMOJI_METRICS_FAMILY } from '#core/text/emoji'
import { resetFontCollection } from '#core/text/font/collection'
import { fontManager } from '#core/text/font/manager'
import { prepareGraphFonts } from '#core/text/prepare'
import {
  fontCoverageDemand,
  fontResolver,
  missingGlyphsByScript,
  type MissingGlyphOccurrence,
  type FontResolutionSnapshot
} from '#core/text/resolver'

/** The faces the canvas chrome draws with, and the plain face text falls back to. */
export interface ChromeFonts {
  text: Font | null
  label: Font | null
  size: Font | null
  /** Inter SemiBold at 11 px, which Figma sets the padding and gap values on the canvas in. */
  value: Font | null
  sectionTitle: Font | null
  componentLabel: Font | null
  /** The profiler HUD's text, which the profiler borrows. */
  hud: Font | null
}

export function createChromeFonts(): ChromeFonts {
  return {
    text: null,
    label: null,
    size: null,
    value: null,
    sectionTitle: null,
    componentLabel: null,
    hud: null
  }
}

export interface PendingFontNode {
  node: SceneNode
  keys: Set<string>
}

/** Font bookkeeping per text layer: demands in flight, saved pictures' generations, and readiness. */
export interface TextFontState {
  readonly pending: Map<string, PendingFontNode>
  readonly pictureGenerations: Map<string, { data: Uint8Array; generation: number }>
  /** Readiness of a text's fonts, found once per layer per font generation; a change to the layer drops it. */
  readonly readiness: Map<
    string,
    { node: SceneNode; generation: number; readiness: NodeFontReadiness }
  >
}

export function createTextFontState(): TextFontState {
  return { pending: new Map(), pictureGenerations: new Map(), readiness: new Map() }
}

export function resolveLabelFontCoverage(
  r: Pick<SkiaRenderer, 'isDestroyed' | 'onFontResolutionSettled'>,
  missing: readonly MissingGlyphOccurrence[],
  resolver = fontResolver
): void {
  if (r.isDestroyed()) return
  for (const [script, characters] of missingGlyphsByScript(missing)) {
    const demand = fontCoverageDemand(script, characters)
    const state = resolver.state(demand).state
    if (state === 'loaded') resolver.exhaust(demand)
    else if (state === 'idle' || state === 'loading') {
      // No fake TEXT node: the shared settlement callback refreshes font generation and repaints.
      void resolver.demand(demand, r.onFontResolutionSettled)
    }
  }
}

export function syncFontGeneration(r: SkiaRenderer): void {
  const generation = fontManager.generation()
  if (generation !== r.fontGeneration) {
    r.renderedBounds.clear()
  }
  r.fontGeneration = generation
}

export function trackFontDemand(r: SkiaRenderer, node: SceneNode, key: string): void {
  const pending = r.textFonts.pending.get(node.id) ?? { node, keys: new Set<string>() }
  pending.node = node
  pending.keys.add(key)
  r.textFonts.pending.set(node.id, pending)
}

export function isTextPictureCurrent(
  r: Pick<SkiaRenderer, 'fontGeneration'> & {
    textFonts: Pick<TextFontState, 'pictureGenerations'>
  },
  node: SceneNode
): boolean {
  const data = node.textPicture
  if (!data) {
    r.textFonts.pictureGenerations.delete(node.id)
    return false
  }
  const cached = r.textFonts.pictureGenerations.get(node.id)
  if (!cached || cached.data !== data) {
    r.textFonts.pictureGenerations.set(node.id, { data, generation: r.fontGeneration })
    return true
  }
  return cached.generation === r.fontGeneration
}

function settleFontDemand(
  r: SkiaRenderer,
  snapshot: FontResolutionSnapshot,
  nodeIds: readonly string[]
): void {
  syncFontGeneration(r)
  for (const nodeId of nodeIds) {
    const pending = r.textFonts.pending.get(nodeId)
    if (pending) {
      pending.node.textPicture = null
      pending.keys.delete(snapshot.key)
      if (pending.keys.size === 0) r.textFonts.pending.delete(nodeId)
    }
    r.textFonts.pictureGenerations.delete(nodeId)
    r.redrawNode(nodeId)
  }
}

export function getFontProvider(r: SkiaRenderer) {
  return r.isDestroyed() || !r.fontProvider ? null : r.fontProvider
}

/**
 * The shared providers that have the section titles' face. Every renderer that loads fonts reads
 * the file again, and the provider would keep each copy.
 */
/** How long optional fonts wait while the canvas navigates before checking the idle state again. */
const BACKGROUND_FONT_NAVIGATION_WAIT_MS = 120

const sectionTitleProviders = new WeakSet<TypefaceFontProvider>()

/** Section titles' face, for the canvas and for the field that renames a title in the page. */
function registerSectionTitleFont(
  r: SkiaRenderer,
  data: ArrayBuffer,
  defaultData: ArrayBuffer | null
) {
  const provider = r.fontProvider
  if (provider && !sectionTitleProviders.has(provider)) {
    sectionTitleProviders.add(provider)
    provider.registerFont(data, SECTION_TITLE_FONT_FAMILY)
    resetFontCollection(provider)
    fontManager.registerFontInBrowser(SECTION_TITLE_FONT_FAMILY, 'SemiBold', data)
  }
  const typeface = r.ck.Typeface.MakeFreeTypeFaceFromData(data)
  if (typeface) {
    try {
      r.chromeFonts.value?.delete()
      r.chromeFonts.value = new r.ck.Font(typeface, VALUE_FONT_SIZE)
    } finally {
      // The font holds its own reference to the face.
      typeface.delete()
    }
  }
  // The chrome's section-title gate exists once the section titles' own face is in, so titles
  // never draw in a fallback face and then swap. Its measurements stay in Inter, as before.
  if (defaultData) {
    const inter = r.ck.Typeface.MakeFreeTypeFaceFromData(defaultData)
    if (inter) {
      try {
        r.chromeFonts.sectionTitle?.delete()
        r.chromeFonts.sectionTitle = new r.ck.Font(inter, SECTION_TITLE_FONT_SIZE)
      } finally {
        inter.delete()
      }
    }
  }
  r.labelParagraphCache.clear()
}

/** Deletes the chrome fonts a load created, before a reload replaces them. */
function clearChromeFonts(r: SkiaRenderer): void {
  for (const key of [
    'text',
    'label',
    'size',
    'value',
    'sectionTitle',
    'componentLabel',
    'hud'
  ] as const) {
    r.chromeFonts[key]?.delete()
    r.chromeFonts[key] = null
  }
}

/**
 * The faces the editor creates text in: the text tool's, and FigJam's for sticky notes, shape
 * labels and connector labels. They load after the first frame, once the canvas can draw in
 * Inter, and a face a document or a tool needs sooner is loaded on demand by text preparation.
 */
const CREATED_TEXT_FACES = uniqBy(
  [
    { family: DEFAULT_FONT_FAMILY, weight: 400 },
    { family: STICKY_FONT_FAMILY, weight: STICKY_FONT_WEIGHT },
    { family: FIGJAM_TYPEFACES.simple.fontFamily, weight: FIGJAM_TYPEFACES.simple.fontWeight },
    { family: CONNECTOR_LABEL_FONT.family, weight: CONNECTOR_LABEL_FONT.weight }
  ].map(({ family, weight }) => ({ family, style: faceLoadKey(weight) })),
  ({ family, style }) => `${family}\u0000${style}`
)

export interface LoadFontsOptions {
  /**
   * Resolves once the first frame can draw in Inter, loading the remaining chrome and creation
   * faces after it. Off unless the growing app canvas asks for it, so direct callers and exports
   * keep awaiting every face.
   */
  background?: boolean
  /** Faces the document uses now, which therefore load before the first frame. */
  documentNeeds?: { emoji?: boolean; sectionTitle?: boolean }
  /** The document graph, read to tell whether a late face changes any text already drawn. */
  graph?: SceneGraph
  /** Whether the host is busy navigating, so the optional faces should wait for its idle. */
  shouldDefer?: () => boolean
  /**
   * Called after the optional faces load and change what a canvas should show: text pictures
   * (`changedScene`) or chrome labels (`changedOverlay`).
   */
  onBackgroundFontsLoaded?: (changed: { changedScene: boolean; changedOverlay: boolean }) => void
}

interface OptionalFontsResult {
  changedScene: boolean
  changedOverlay: boolean
}

function createChromeTextFonts(r: SkiaRenderer, data: ArrayBuffer): void {
  const typeface = r.ck.Typeface.MakeFreeTypeFaceFromData(data)
  if (!typeface) return
  try {
    r.chromeFonts.text?.delete()
    r.chromeFonts.label?.delete()
    r.chromeFonts.size?.delete()
    r.chromeFonts.componentLabel?.delete()
    r.chromeFonts.hud?.delete()
    r.chromeFonts.text = new r.ck.Font(typeface, DEFAULT_FONT_SIZE)
    r.chromeFonts.label = new r.ck.Font(typeface, LABEL_FONT_SIZE)
    r.chromeFonts.size = new r.ck.Font(typeface, SIZE_FONT_SIZE)
    r.chromeFonts.componentLabel = new r.ck.Font(typeface, COMPONENT_LABEL_FONT_SIZE)
    r.chromeFonts.hud = new r.ck.Font(typeface, HUD_FONT_SIZE)
    r.profiler.setFont(r.chromeFonts.hud)
  } finally {
    // The fonts hold their own references to the face.
    typeface.delete()
  }
}

function graphHasText(graph: SceneGraph | undefined): boolean {
  if (!graph) return true
  for (const node of graph.getAllNodes()) if (node.type === 'TEXT') return true
  return false
}

async function loadOptionalFonts(
  r: SkiaRenderer,
  token: number,
  defaultData: ArrayBuffer | null,
  remaining: { sectionTitle: boolean; emoji: boolean; created: boolean },
  graph: SceneGraph | undefined
): Promise<OptionalFontsResult> {
  if (r.isDestroyed()) return { changedScene: false, changedOverlay: false }
  const generationBefore = fontManager.generation()
  const [titleData] = await Promise.all([
    remaining.sectionTitle
      ? fontManager.fetchBundledFont(SECTION_TITLE_FONT_URL).catch(() => null)
      : Promise.resolve(null),
    remaining.emoji
      ? fontManager.loadFont(EMOJI_METRICS_FAMILY, 'Regular').catch(() => null)
      : Promise.resolve(null),
    ...(remaining.created
      ? CREATED_TEXT_FACES.map(({ family, style }) =>
          fontManager.loadFont(family, style).catch(() => null)
        )
      : [])
  ])
  if (r.isDestroyed() || r.fontLoadToken !== token)
    return { changedScene: false, changedOverlay: false }
  let titleRegistered = false
  if (titleData) {
    registerSectionTitleFont(r, titleData, defaultData)
    titleRegistered = true
  }
  syncFontGeneration(r)
  const changedByFonts = fontManager.generation() !== generationBefore
  const changedScene = changedByFonts && graphHasText(graph)
  if (changedScene) r.invalidateAllPictures()
  return { changedScene, changedOverlay: titleRegistered || changedByFonts }
}

export async function loadFonts(
  r: SkiaRenderer,
  onFallbackFontsLoaded?: () => void,
  options: LoadFontsOptions = {}
): Promise<void> {
  if (r.isDestroyed()) return
  const token = ++r.fontLoadToken
  r.onFontResolutionSettled = (snapshot, nodeIds) => {
    if (r.isDestroyed()) return
    settleFontDemand(r, snapshot, nodeIds)
    onFallbackFontsLoaded?.()
  }
  if (r.fontProvider) fontManager.releaseProvider(r.fontProvider)
  r.fontProvider = fontManager.acquireProvider(r.ck)
  clearChromeFonts(r)
  syncFontGeneration(r)

  const background = options.background === true
  const needs = options.documentNeeds ?? { emoji: true, sectionTitle: true }
  // The first frame draws in Inter, plus the faces the document it opens uses now. The rest
  // arrive after the frame, or on demand when a tool creates text in one of them.
  const criticalTitle = !background || needs.sectionTitle === true
  const criticalEmoji = !background || needs.emoji === true
  const criticalCreated = !background
  const [fontData, titleData] = await Promise.all([
    fontManager.loadFont(DEFAULT_FONT_FAMILY, 'Regular'),
    criticalTitle
      ? fontManager.fetchBundledFont(SECTION_TITLE_FONT_URL).catch(() => null)
      : Promise.resolve(null),
    criticalEmoji
      ? fontManager.loadFont(EMOJI_METRICS_FAMILY, 'Regular').catch(() => null)
      : Promise.resolve(null),
    ...(criticalCreated
      ? CREATED_TEXT_FACES.map(({ family, style }) =>
          fontManager.loadFont(family, style).catch(() => null)
        )
      : [])
  ])
  if (r.isDestroyed()) return
  if (fontData) createChromeTextFonts(r, fontData)
  if (titleData) registerSectionTitleFont(r, titleData, fontData)

  r.fontsLoaded = true
  syncFontGeneration(r)
  r.invalidateAllPictures()
  if (!background) {
    r.backgroundFonts = null
    return
  }

  const remaining = {
    sectionTitle: !criticalTitle,
    emoji: !criticalEmoji,
    created: true
  }
  const finish = (result: OptionalFontsResult) => {
    if (r.isDestroyed() || r.fontLoadToken !== token) return
    if (result.changedScene || result.changedOverlay) {
      options.onBackgroundFontsLoaded?.(result)
    }
  }
  const optional = new Promise<void>((resolve) => {
    const done = () => {
      if (r.backgroundFonts === optional) r.backgroundFonts = null
      resolve()
    }
    const load = () => {
      if (r.isDestroyed() || r.fontLoadToken !== token) {
        if (!r.isDestroyed()) done()
        else resolve()
        return
      }
      if (options.shouldDefer?.() === true) {
        setTimeout(load, BACKGROUND_FONT_NAVIGATION_WAIT_MS)
        return
      }
      void loadOptionalFonts(r, token, fontData, remaining, options.graph)
        .then(finish)
        .catch((error: unknown) => {
          if (!r.isDestroyed()) console.warn('Optional fonts could not be loaded:', error)
        })
        .finally(done)
    }
    // Prefer real idle time so optional faces never compete with the first interaction, and
    // keep them until navigation rests. Engines without requestIdleCallback (Safari 16.4) take
    // the next task instead.
    const requestIdle = Reflect.get(globalThis, 'requestIdleCallback') as
      | ((callback: () => void, options?: { timeout?: number }) => number)
      | undefined
    if (typeof requestIdle === 'function') requestIdle(load, { timeout: 2000 })
    else setTimeout(load, 0)
  })
  r.backgroundFonts = optional
}

export async function whenFontsSettled(r: SkiaRenderer): Promise<void> {
  if (!r.fontsLoaded) return
  while (r.backgroundFonts) {
    await r.backgroundFonts
    if (r.isDestroyed()) return
  }
}

interface PreparedExport {
  graph: SceneGraph
  pageId: string
  nodeIdsKey: string
  version: number
  layoutVersion: number
  fontGeneration: number
}

const preparedExports = new WeakMap<SkiaRenderer, PreparedExport>()

export async function prepareForExport(
  r: SkiaRenderer,
  graph: SceneGraph,
  pageId: string,
  nodeIds: string[]
): Promise<void> {
  await whenFontsSettled(r)
  const nodeIdsKey = nodeIds.join('\0')
  const version = graphVersion(graph)
  const generation = fontManager.generation()
  const last = preparedExports.get(r)
  if (
    last?.graph === graph &&
    last.pageId === pageId &&
    last.nodeIdsKey === nodeIdsKey &&
    last.version === version &&
    last.fontGeneration === generation
  ) {
    return
  }
  const { computeAllLayouts } = await import('#core/layout')
  await prepareGraphFonts(graph, nodeIds)
  syncFontGeneration(r)
  const layoutVersion = graphLayoutVersion(graph)
  const fontGeneration = fontManager.generation()
  if (
    last?.graph === graph &&
    last.layoutVersion === layoutVersion &&
    last.fontGeneration === fontGeneration
  ) {
    preparedExports.set(r, {
      graph,
      pageId,
      nodeIdsKey,
      version: graphVersion(graph),
      layoutVersion,
      fontGeneration
    })
    return
  }
  withTextMeasurer(
    (node, maxWidth) => r.measureTextNode(node, maxWidth),
    () =>
      withTextBaselineMeasurer(
        (node) => r.measureTextBaseline(node),
        () => graph.applyDerivedLayoutDuring(() => computeAllLayouts(graph, pageId))
      )
  )
  preparedExports.set(r, {
    graph,
    pageId,
    nodeIdsKey,
    version: graphVersion(graph),
    layoutVersion: graphLayoutVersion(graph),
    fontGeneration: fontManager.generation()
  })
}
