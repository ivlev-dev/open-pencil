export { tintedIconPath } from './artwork'
export { defaultIcons } from './default'
export { createIconProvider, iconify } from './icon-source'
export {
  createIconifyProvider,
  parseIconName,
  type IconProvider,
  type IconSearchOptions
} from './provider'
export {
  detachIcon,
  drawIcon,
  iconColor,
  placeIcon,
  recolorIcon,
  swapIcon,
  type PlaceIconOptions
} from './render'
export { iconOptionApplies, resolveIconOptions } from './options'
export type { IconCollection, IconData, IconOption, IconPath, IconSearchResult } from './types'
export { createMaterialSymbolsProvider } from './material-symbols/provider'
export { MATERIAL_SYMBOLS_PREFIXES } from './material-symbols/sets'
export { createIconSetsProvider, type IconSetSource, type IconSetsOptions } from './sets'
export {
  createSFSymbolsProvider,
  SF_SYMBOLS_PREFIX,
  type SFSymbolsHost
} from './sf-symbols/provider'
