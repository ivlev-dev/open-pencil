import { instantiateFigCrate, figCrateMode, type FigCrateExports } from './load'

/** One page in a `.fig` file's saved order, read by the crate. */
export interface FigCratePageManifestEntry {
  sourceId: string
  name: string
  position: string | null
  internalOnly: boolean
}

/** Values in a manifest row: the page is internal only, and it has a saved position. */
const MANIFEST_INTERNAL = 1
const MANIFEST_POSITION = 2
const MANIFEST_ROW = 7

/** UTF-8 strings a failed row read: the crate's error message. */
function errorMessage(crate: FigCrateExports): string {
  const start = crate.error()
  const length = crate.error_length()
  return new TextDecoder().decode(new Uint8Array(crate.memory.buffer, start, length))
}

/**
 * Reads a `.fig` file's page manifest with the Rust crate, without building its record index.
 * Rows and strings are read as views of the module's memory; the instance is released once the
 * strings are decoded. Throws when the module cannot load or the file has no Figma canvas.
 */
export async function readFigCrateManifest(file: Uint8Array): Promise<FigCratePageManifestEntry[]> {
  if (file.byteLength === 0) throw new Error('not a .fig file')
  const crate = await instantiateFigCrate()
  try {
    const pointer = crate.alloc(file.byteLength)
    new Uint8Array(crate.memory.buffer, pointer, file.byteLength).set(file)
    const count = crate.open_manifest(pointer, file.byteLength)
    if (count < 0) throw new Error(errorMessage(crate))
    if (count === 0) return []
    const rows = new Uint32Array(crate.memory.buffer, crate.manifest_rows(), count * MANIFEST_ROW)
    const strings = new Uint8Array(
      crate.memory.buffer,
      crate.manifest_strings(),
      crate.manifest_strings_length()
    )
    const decoder = new TextDecoder()
    const pages: FigCratePageManifestEntry[] = []
    for (let at = 0; at < count; at++) {
      const row = at * MANIFEST_ROW
      const session = rows[row]
      const local = rows[row + 1]
      const nameOffset = rows[row + 2]
      const nameLength = rows[row + 3]
      const positionOffset = rows[row + 4]
      const positionLength = rows[row + 5]
      const flags = rows[row + 6]
      const name = decoder.decode(strings.subarray(nameOffset, nameOffset + nameLength))
      const position =
        (flags & MANIFEST_POSITION) !== 0
          ? decoder.decode(strings.subarray(positionOffset, positionOffset + positionLength))
          : null
      pages.push({
        sourceId: `${session}:${local}`,
        name,
        position,
        internalOnly: (flags & MANIFEST_INTERNAL) !== 0
      })
    }
    return pages
  } finally {
    crate.close()
  }
}

let warned = false

/**
 * Reads the manifest with the Rust crate, or returns null when the crate is turned off or its
 * module cannot load or read the file, so the caller keeps the TypeScript reader as its fallback.
 */
export async function tryReadFigCrateManifest(
  file: Uint8Array
): Promise<FigCratePageManifestEntry[] | null> {
  if (figCrateMode() === 'off') return null
  try {
    return await readFigCrateManifest(file)
  } catch (error) {
    if (!warned) {
      warned = true
      console.warn('The Rust .fig manifest reader is unavailable; using TypeScript:', error)
    }
    return null
  }
}
