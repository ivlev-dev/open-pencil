import { isPlainObject } from 'es-toolkit'
import type {
  FontProperties,
  GoogleFamilyOptions,
  RemoteFontSource,
  providers,
  ResolveFontOptions,
  Unifont,
  UnifontOptions
} from 'unifont'

import type { WebFontStore } from '#core/text/font/sources'
import type { WebFontProviderId } from '#core/text/web-font/resolver'
import { webFontMetadataKey, webFontProviderKey } from '#core/text/web-font/store'

type UnifontProviders = typeof providers
export type WebFontProvider =
  | ReturnType<UnifontProviders['google']>
  | ReturnType<UnifontProviders['googleicons']>
  | ReturnType<UnifontProviders['fontsource']>
  | ReturnType<UnifontProviders['bunny']>
  | ReturnType<UnifontProviders['fontshare']>
/** One or more providers behind a provider setting. */
export type WebFontProviders = [WebFontProvider, ...WebFontProvider[]]
export type WebUnifont = Unifont<WebFontProviders>
export type WebFontResolveOptions = Pick<
  ResolveFontOptions<{ google?: GoogleFamilyOptions }>,
  'weights' | 'styles' | 'formats' | 'subsets' | 'variableAxis' | 'options'
>

/**
 * The unifont providers behind each provider setting. Google serves its Material Symbols from
 * its icon catalogue, as variable fonts with every axis, so its setting covers both. Built from
 * the loaded module so importing the editor does not load unifont until a web font resolves.
 */
function providerFactories(
  unifont: typeof providers
): Record<WebFontProviderId, () => WebFontProviders> {
  return {
    google: () => [unifont.google(), unifont.googleicons()],
    fontsource: () => [unifont.fontsource()],
    bunny: () => [unifont.bunny()],
    fontshare: () => [unifont.fontshare()]
  }
}

/** How a provider is reached: over the network, or only from what a store already holds. */
export type WebFontReach = 'online' | 'stored'

function unifontStorage(
  store: WebFontStore,
  provider: WebFontProviderId,
  reach: WebFontReach
): NonNullable<UnifontOptions['storage']> {
  let marked = false
  return {
    async getItem(key) {
      // A store that fails to read counts as empty, so the provider still starts and downloads.
      const entry = await store.getItem(webFontMetadataKey(key)).catch((error: unknown) => {
        console.warn(`[fonts] Could not read stored font metadata ${key}:`, error)
        return null
      })
      // Read from the store alone, an answer past unifont's week still names the files kept.
      return reach === 'stored' && isPlainObject(entry)
        ? { ...entry, expires: Number.MAX_SAFE_INTEGER }
        : entry
    },
    async setItem(key, value) {
      await store.setItem(webFontMetadataKey(key), value)
      if (marked) return
      // Marked only once written, so a failed marker write is tried again with the next answer.
      await store.setItem(webFontProviderKey(provider), true)
      marked = true
    }
  }
}

export async function createProviderUnifont(
  provider: WebFontProviderId,
  store: WebFontStore | null = null,
  reach: WebFontReach = 'online'
): Promise<WebUnifont> {
  // In a page unifont sends provider requests to its hosted proxy; ours go through the host's
  // fetch, which reaches the providers itself.
  const { createUnifont, providers } = await import('unifont')
  return createUnifont(providerFactories(providers)[provider](), {
    throwOnError: false,
    apiBase: false,
    ...(store ? { storage: unifontStorage(store, provider, reach) } : {})
  })
}

/**
 * The weights to ask for a style in, and the other axes: a variable family's whole range, so one
 * file draws every weight and axis it has, or the style's own weight. unifont narrows each range
 * to what the provider serves.
 */
export function requestedAxes(
  properties: FontProperties | undefined,
  weight: number
): Pick<WebFontResolveOptions, 'weights' | 'variableAxis'> {
  const axes = properties?.axes ?? []
  const wght = axes.find((axis) => axis.tag === 'wght')
  const range = wght
    ? [wght.min, wght.max]
    : properties?.weights
        ?.map((value) => value.split(' ').map(Number))
        .find((bounds) => bounds.length === 2)
  const [min = weight, max = weight] = range ?? []
  if (!range || weight < min || weight > max) return { weights: [String(weight)] }
  const others = axes.filter((axis) => axis.tag !== 'wght' && axis.tag !== 'ital')
  return {
    weights: [`${min} ${max}`],
    variableAxis: Object.fromEntries(
      others.map((axis) => [axis.tag, [{ min: axis.min, max: axis.max }]])
    )
  }
}

export function isRemoteFontSource(
  source: RemoteFontSource | { name: string }
): source is RemoteFontSource {
  return 'url' in source
}
