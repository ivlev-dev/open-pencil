import type { IconPaint, IconTintPaint } from './schema'

/** Which paint a tinted paint entry is. */
export function tintedPaintKind(entry: IconTintPaint): IconPaint {
  return typeof entry === 'string' ? entry : entry.paint
}
