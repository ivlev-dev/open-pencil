import type { Fill } from '../types'

/** The image a paint draws: an IMAGE paint's own, or the poster frame of a VIDEO paint. */
export function drawnImageHash(paint: Pick<Fill, 'type' | 'imageHash'>): string | undefined {
  return paint.type === 'IMAGE' || paint.type === 'VIDEO' ? paint.imageHash : undefined
}

/** The images `paints` show, by their hashes: a VIDEO paint shows its poster frame. */
export function imagePaintHashes(paints: Iterable<Fill>): string[] {
  return [...paints].flatMap((paint) => drawnImageHash(paint) ?? [])
}
