import type { TileWorldBounds } from '#core/canvas/renderer/tiles/geometry'

/** The validated crop of a PNG encode: pixels outside it are left out. */
export interface PNGCrop {
  minX: number
  minY: number
  outWidth: number
  outHeight: number
}

/** The PNG pieces shared by the synchronous encoder and its browser worker. */
export const PNG_SIGNATURE = Uint8Array.of(137, 80, 78, 71, 13, 10, 26, 10)

const CRC_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let value = n
    for (let bit = 0; bit < 8; bit++) {
      value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1
    }
    table[n] = value >>> 0
  }
  return table
})()

function crc32(bytes: Uint8Array, start: number, end: number): number {
  let crc = 0xffffffff
  for (let index = start; index < end; index++) {
    crc = CRC_TABLE[(crc ^ bytes[index]) & 0xff] ^ (crc >>> 8)
  }
  return (crc ^ 0xffffffff) >>> 0
}

function pngChunk(type: string, data: Uint8Array): Uint8Array<ArrayBuffer> {
  const chunk = new Uint8Array(12 + data.length)
  const view = new DataView(chunk.buffer)
  view.setUint32(0, data.length)
  for (let index = 0; index < 4; index++) chunk[4 + index] = type.charCodeAt(index)
  chunk.set(data, 8)
  view.setUint32(8 + data.length, crc32(chunk, 4, 8 + data.length))
  return chunk
}

const NONE = 0
const SUB = 1
const UP = 2

/** Sum of byte magnitudes as PNG's filter heuristic counts them, signed around 128. */
function byteCost(value: number): number {
  return value < 128 ? value : 256 - value
}

/** The cheapest PNG row filter among none, sub, and up, sampled on rows across the image. */
function chooseFilter(rgba: Uint8Array, width: number, crop: PNGCrop): number {
  const { minX, minY, outWidth, outHeight } = crop
  const rowBytes = outWidth * 4
  const samples = Math.min(outHeight, 16)
  let best = NONE
  let bestCost = Number.POSITIVE_INFINITY
  for (const filter of [NONE, SUB, UP]) {
    let cost = 0
    for (let sample = 0; sample < samples; sample++) {
      const y = minY + (samples === 1 ? 0 : Math.floor((sample * (outHeight - 1)) / (samples - 1)))
      const row = y * width * 4 + minX * 4
      const previous = row - width * 4
      for (let x = 0; x < rowBytes; x++) {
        const value = rgba[row + x]
        let predicted = 0
        if (filter === SUB && x >= 4) predicted = rgba[row + x - 4]
        else if (filter === UP && y > 0) predicted = rgba[previous + x]
        cost += byteCost((value - predicted) & 0xff)
      }
    }
    if (cost < bestCost) {
      bestCost = cost
      best = filter
    }
  }
  return best
}

function filterRows(
  rgba: Uint8Array,
  width: number,
  crop: PNGCrop,
  filter: number
): Uint8Array<ArrayBuffer> {
  const { minX, minY, outWidth, outHeight } = crop
  const stride = width * 4
  const rowBytes = outWidth * 4
  const filtered = new Uint8Array((rowBytes + 1) * outHeight)
  for (let y = 0; y < outHeight; y++) {
    const source = (minY + y) * stride + minX * 4
    const destination = y * (rowBytes + 1)
    filtered[destination] = filter
    const target = destination + 1
    if (filter === NONE) {
      filtered.set(rgba.subarray(source, source + rowBytes), target)
    } else if (filter === SUB) {
      for (let x = 0; x < rowBytes; x++) {
        const left = x >= 4 ? rgba[source + x - 4] : 0
        filtered[target + x] = (rgba[source + x] - left) & 0xff
      }
    } else {
      const previous = source - stride
      for (let x = 0; x < rowBytes; x++) {
        const above = minY + y > 0 ? rgba[previous + x] : 0
        filtered[target + x] = (rgba[source + x] - above) & 0xff
      }
    }
  }
  return filtered
}

const BYTE = Math.fround(1 / 255)
const FULL = Math.fround(255)

function roundHalfToEven(value: number): number {
  const floor = Math.floor(value)
  const fraction = value - floor
  if (fraction > 0.5) return floor + 1
  if (fraction < 0.5) return floor
  return floor % 2 === 0 ? floor : floor + 1
}

let unpremultiplyTable: Uint8Array | null = null

/**
 * The map Skia's sRGB readPixels applies to premultiplied 8-bit RGBA: `table[(a << 8) | c]` is
 * the straight-alpha byte for a premultiplied channel byte `c` at alpha `a`. Skia loads channels
 * as `b * (1/255)` in float32, multiplies by `1 / alpha` and stores `x * 255` rounded half to
 * even; computing it here keeps the browser worker and raster readback byte-identical to Skia
 * without a readback of its own.
 */
export function premultipliedUnpremultiplyTable(): Uint8Array {
  if (unpremultiplyTable) return unpremultiplyTable
  const table = new Uint8Array(256 * 256)
  for (let a = 1; a < 256; a++) {
    const inverse = Math.fround(1 / Math.fround(a * BYTE))
    for (let c = 1; c < 256; c++) {
      const straightened = Math.fround(Math.fround(c * BYTE) * inverse)
      const value = roundHalfToEven(Math.fround(straightened * FULL))
      // A channel rounded a level above its alpha clamps, as Skia's float-to-byte store does.
      table[(a << 8) | c] = Math.min(255, value)
    }
  }
  unpremultiplyTable = table
  return table
}

/**
 * Replaces premultiplied RGBA pixels in place with unpremultiplied ones, as Skia's readPixels
 * renders them: `table[(a << 8) | c]` maps a premultiplied channel byte at alpha `a` to straight
 * alpha. Opaque pixels need no mapping.
 */
export function unpremultiplyPixels(pixels: Uint8Array, table: Uint8Array): void {
  for (let i = 0; i < pixels.length; i += 4) {
    const a = pixels[i + 3]
    if (a === 255) continue
    if (a === 0) {
      pixels[i] = 0
      pixels[i + 1] = 0
      pixels[i + 2] = 0
      continue
    }
    const base = a << 8
    pixels[i] = table[base | pixels[i]]
    pixels[i + 1] = table[base | pixels[i + 1]]
    pixels[i + 2] = table[base | pixels[i + 2]]
  }
}

/** Bounding box of pixels with non-zero alpha, or null when every pixel is transparent. */
export function alphaBoundsOf(
  pixels: Uint8Array,
  width: number,
  height: number
): { minX: number; minY: number; maxX: number; maxY: number } | null {
  let minX = width
  let minY = height
  let maxX = -1
  let maxY = -1

  for (let y = 0; y < height; y++) {
    const row = y * width * 4
    for (let x = 0; x < width; x++) {
      if (pixels[row + x * 4 + 3] === 0) continue
      minX = Math.min(minX, x)
      minY = Math.min(minY, y)
      maxX = Math.max(maxX, x + 1)
      maxY = Math.max(maxY, y + 1)
    }
  }

  if (maxX < minX || maxY < minY) return null
  return { minX, minY, maxX, maxY }
}

export const MIN_TRANSPARENT_TRIM_INSET = 2

export function shouldTrimAlphaBounds(
  alphaBounds: NonNullable<ReturnType<typeof alphaBoundsOf>>,
  width: number,
  height: number
): boolean {
  return (
    Math.max(
      alphaBounds.minX,
      alphaBounds.minY,
      width - alphaBounds.maxX,
      height - alphaBounds.maxY
    ) >= MIN_TRANSPARENT_TRIM_INSET
  )
}

/** The crop that trims transparent margins the same way as the sync encoder, or undefined. */
export function transparentCrop(
  pixels: Uint8Array,
  width: number,
  height: number
): TileWorldBounds | undefined {
  const bounds = alphaBoundsOf(pixels, width, height)
  return bounds && shouldTrimAlphaBounds(bounds, width, height) ? bounds : undefined
}

/** Validates the requested crop against the pixel buffer; null when the size or pixels are invalid. */
export function resolvePNGCrop(
  width: number,
  height: number,
  pixelLength: number,
  crop?: TileWorldBounds
): PNGCrop | null {
  const minX = crop?.minX ?? 0
  const minY = crop?.minY ?? 0
  const outWidth = crop ? crop.maxX - crop.minX : width
  const outHeight = crop ? crop.maxY - crop.minY : height
  if (
    !Number.isInteger(outWidth) ||
    !Number.isInteger(outHeight) ||
    outWidth <= 0 ||
    outHeight <= 0 ||
    minX < 0 ||
    minY < 0 ||
    minX + outWidth > width ||
    minY + outHeight > height ||
    pixelLength < width * height * 4
  ) {
    return null
  }
  return { minX, minY, outWidth, outHeight }
}

/** PNG-scanline filters the pixels of `crop` with the cheapest of none, sub, and up. */
export function filterPNGRows(
  rgba: Uint8Array,
  width: number,
  crop: PNGCrop
): Uint8Array<ArrayBuffer> {
  const filter = chooseFilter(rgba, width, crop)
  return filterRows(rgba, width, crop, filter)
}

/** Wraps filtered scanlines in the PNG container, with sRGB and a single IDAT chunk. */
export function assemblePNG(crop: PNGCrop, compressed: Uint8Array): Uint8Array<ArrayBuffer> {
  const header = new Uint8Array(13)
  const headerView = new DataView(header.buffer)
  headerView.setUint32(0, crop.outWidth)
  headerView.setUint32(4, crop.outHeight)
  header[8] = 8
  header[9] = 6
  const chunks = [
    PNG_SIGNATURE,
    pngChunk('IHDR', header),
    pngChunk('sRGB', Uint8Array.of(0)),
    pngChunk('IDAT', compressed),
    pngChunk('IEND', new Uint8Array())
  ]
  const total = chunks.reduce((length, chunk) => length + chunk.length, 0)
  const png = new Uint8Array(total)
  let offset = 0
  for (const chunk of chunks) {
    png.set(chunk, offset)
    offset += chunk.length
  }
  return png
}

/** Deflates bytes as a zlib stream (PNG's IDAT format) through the platform CompressionStream. */
export async function deflateWithCompressionStream(
  bytes: Uint8Array<ArrayBuffer>
): Promise<Uint8Array> {
  const body = new Response(bytes).body
  if (!body) throw new Error('No readable body for PNG compression')
  const compressed = body.pipeThrough(new CompressionStream('deflate'))
  const buffer = await new Response(compressed).arrayBuffer()
  return new Uint8Array(buffer)
}

/** Message from the main thread to the PNG worker. */
export interface PNGWorkerRequest {
  id: number
  rgba: Uint8Array
  width: number
  /** Height of premultiplied `rgba` pixels, which the worker crops and unpremultiplies. */
  height?: number
  crop?: PNGCrop
  /** `rgba` holds premultiplied pixels that the worker unpremultiplies before filtering. */
  premultiplied?: boolean
  /** Trim transparent margins as the sync encoder does, computed by the worker. */
  trimTransparent?: boolean
}

/** The PNG worker's answer: the file's bytes transferred, or why the encode failed. */
export interface PNGWorkerResponse {
  id: number
  png?: ArrayBuffer
  error?: string
}
