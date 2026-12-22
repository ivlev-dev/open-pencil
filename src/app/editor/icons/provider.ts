import { invoke } from '@tauri-apps/api/core'
import { platform } from '@tauri-apps/plugin-os'

import type { Editor } from '@open-pencil/core'
import type { SkiaRenderer } from '@open-pencil/core/canvas'
import {
  createIconProvider,
  createSFSymbolsProvider,
  SF_SYMBOLS_PREFIX
} from '@open-pencil/core/icons'
import type * as IconMatchModule from '@open-pencil/core/icons/match'
import type { IconMatcher, IconMatcherServices } from '@open-pencil/core/icons/match'
import { untilAborted } from '@open-pencil/std/timing'

import { browserWebFontFetch } from '@/app/editor/fonts/browser-fetch'
import { appPreferences } from '@/app/settings/preferences/store'
import { tauriFetch } from '@/app/tauri/http'
import { IS_TAURI } from '@/constants'

/**
 * SF Symbols, drawn by the desktop app on a Mac that can draw them. Elsewhere the set is still
 * listed, as unavailable, so the icon picker can say where it is offered.
 */
const sfSymbols = createSFSymbolsProvider(
  IS_TAURI && platform() === 'macos'
    ? {
        catalogue: () => invoke<string | null>('sf_symbols_catalogue'),
        render: (request) => invoke<string | null>('sf_symbols_render', { request })
      }
    : null
)

/** How the app reaches icon sets' files on a CDN, as it reaches web fonts. */
const iconSetFetch = IS_TAURI ? tauriFetch : browserWebFontFetch

/**
 * The app's icons: Iconify's, with Material Symbols drawn from Google's fonts, reached as the app's
 * web fonts are, and SF Symbols.
 */
export const appIcons = createIconProvider(iconSetFetch, [
  { prefixes: [SF_SYMBOLS_PREFIX], provider: sfSymbols }
])

let loadedIndex: ReturnType<IconMatcherServices['index']> | undefined

/** whaticon's index, downloaded once for every import; a failed download is tried again. */
function iconIndex(match: typeof IconMatchModule) {
  loadedIndex ??= match.fetchIconIndex(iconSetFetch).catch((error: unknown) => {
    loadedIndex = undefined
    throw error
  })
  return loadedIndex
}

/**
 * Names the icons one imported HTML page draws, drawn with the editor's renderer as library
 * thumbnails are. Each import gets its own matcher, so what it compared goes with it; the index
 * is shared. When `signal` aborts, as a newer import supersedes this one, the import stops
 * waiting for its icons. The matcher and drawing code load on the first import.
 */
export function appIconMatcher(renderer: SkiaRenderer, signal?: AbortSignal): IconMatcher {
  let matcher: Promise<IconMatcher> | undefined
  const load = () => {
    matcher ??= Promise.all([
      import('@open-pencil/core/icons/match'),
      import('@open-pencil/core/io/formats/raster')
    ]).then(([match, raster]) => {
      const codec = raster.createCanvasKitRasterCodec(renderer.ck)
      return match.createIconMatcher({
        index: () => iconIndex(match),
        icons: appIcons,
        draw: async (graph, pageId, nodeId, scale) => {
          const png = await raster.renderNodesToImageAsync(
            renderer.ck,
            renderer,
            graph,
            pageId,
            [nodeId],
            { scale, format: 'PNG' }
          )
          return png && codec.decode(png)
        }
      })
    })
    return matcher
  }
  const matchIcons: IconMatcher = (svgs) => load().then((loaded) => loaded(svgs))
  return signal ? (svgs) => untilAborted(matchIcons(svgs), signal) : matchIcons
}

/**
 * The matcher HTML brought into `editor` names its icons with, by import, paste, or Place; none
 * when the setting is off or the editor has no renderer yet.
 */
export function importIconMatcher(
  editor: Pick<Editor, 'renderer'>,
  signal?: AbortSignal
): IconMatcher | undefined {
  const { renderer } = editor
  return renderer && appPreferences.value.import.nameIcons
    ? appIconMatcher(renderer, signal)
    : undefined
}
