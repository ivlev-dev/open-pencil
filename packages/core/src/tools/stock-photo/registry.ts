/** The stock photo services the app can register and use, without the network clients. */
export interface StockPhotoResult {
  /**
   * The image at a size that covers a square `size` pixels on a side, so a FILL of a layer whose
   * longer side is `size` never enlarges it. Each service sizes its photos its own way.
   */
  imageURL(size: number): string
  /** What the photo shows, as the service describes it; null when it gives no description. */
  description: string | null
  /** A small image for a grid of results. */
  thumbnailURL: string
  width: number
  height: number
  photographer: string
  /** The photographer's page, which the services ask credits to link to. */
  photographerURL: string
  /** The photo's own page on the service. */
  pageURL: string
  sourceId: string
}

export type StockPhotoOrientation = 'landscape' | 'portrait' | 'square'

export interface StockPhotoSearchOptions {
  perPage: number
  /** Results page, from 1. */
  page?: number
  /** Any shape when unset. */
  orientation?: StockPhotoOrientation
}

export interface StockPhotoProvider {
  name: string
  /** The service's name as people know it: "Pexels". */
  label: string
  /** The service's own site, which credits link to beside the photographer. */
  siteURL: string
  search(query: string, options: StockPhotoSearchOptions): Promise<StockPhotoResult[]>
  /** The photos the service shows before a search: Unsplash's editorial feed, Pexels' curated. */
  browse?(options: StockPhotoSearchOptions): Promise<StockPhotoResult[]>
  /**
   * Tells the service a photo was used, which Unsplash's API terms require of every placed
   * photo; services that do not ask for it leave this out.
   */
  reportUse?(photo: StockPhotoResult): Promise<void>
}

const providers = new Map<string, StockPhotoProvider>()
let activeProviderId: string | null = null

export function registerStockPhotoProvider(provider: StockPhotoProvider): void {
  providers.set(provider.name, provider)
  if (!activeProviderId) activeProviderId = provider.name
}

/** Removes a service, as when its key goes; the chosen one falls back to another with a key. */
export function unregisterStockPhotoProvider(name: string): void {
  providers.delete(name)
}

export function setActiveStockPhotoProvider(name: string | null): void {
  activeProviderId = name
}

export function getStockPhotoProviders(): string[] {
  return [...providers.keys()]
}

/** The chosen service, or the first one with a key once the chosen one's key is removed. */
export function getActiveProvider(): StockPhotoProvider | null {
  const active = activeProviderId ? providers.get(activeProviderId) : undefined
  return active ?? providers.values().next().value ?? null
}

/** The registered service called `name`, such as "pexels", or null without its key. */
export function getStockPhotoProvider(name: string): StockPhotoProvider | null {
  return providers.get(name) ?? null
}

/**
 * What one request with a key says about it: it works, the service refused it, the hourly
 * limit is used up, or the service could not be reached or answered something else.
 */
export type StockPhotoKeyCheck = 'ok' | 'rejected' | 'rate-limited' | 'network' | 'failed'
