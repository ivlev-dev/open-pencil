import type { IconProvider } from './provider'

/**
 * The icon provider hosts use unless they pass one of their own, created on first use: it is
 * Iconify, Material Symbols, and the set catalog, which a session that draws no icons never needs.
 */
let provider: Promise<IconProvider> | null = null
function defaultProvider(): Promise<IconProvider> {
  return (provider ??= import('./icon-source').then((module) => module.createIconProvider()))
}

export const defaultIcons: IconProvider = {
  async search(query, options) {
    return (await defaultProvider()).search(query, options)
  },
  async icons(names, size, options) {
    return (await defaultProvider()).icons(names, size, options)
  },
  async previews(names) {
    return (await defaultProvider()).previews(names)
  },
  async collections() {
    return (await defaultProvider()).collections()
  },
  async browse(prefix) {
    return (await defaultProvider()).browse(prefix)
  }
}
