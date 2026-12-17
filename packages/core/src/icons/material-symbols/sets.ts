import type { IconOption } from '#core/icons/types'

/** Material Symbols' sets, each one of Google's three fonts. */
export const MATERIAL_SYMBOLS_PREFIXES = [
  'material-symbols-outlined',
  'material-symbols-rounded',
  'material-symbols-sharp'
] as const

export type MaterialSymbolsPrefix = (typeof MATERIAL_SYMBOLS_PREFIXES)[number]

/** The font each set is drawn from. */
export const MATERIAL_SYMBOLS_SETS: Readonly<Record<MaterialSymbolsPrefix, string>> = {
  'material-symbols-outlined': 'Material Symbols Outlined',
  'material-symbols-rounded': 'Material Symbols Rounded',
  'material-symbols-sharp': 'Material Symbols Sharp'
}

export function isMaterialSymbolsPrefix(prefix: string): prefix is MaterialSymbolsPrefix {
  return MATERIAL_SYMBOLS_PREFIXES.some((known) => known === prefix)
}

/** The axes Google serves Material Symbols with, as the icon's options, in its request order. */
export const MATERIAL_SYMBOLS_OPTIONS = [
  { key: 'opsz', name: 'Optical size', min: 20, max: 48, default: 24, step: 1 },
  { key: 'wght', name: 'Weight', min: 100, max: 700, default: 400, step: 1 },
  { key: 'FILL', name: 'Fill', min: 0, max: 1, default: 0, step: 1 },
  { key: 'GRAD', name: 'Grade', min: -50, max: 200, default: 0, step: 1 }
] as const satisfies readonly IconOption[]
