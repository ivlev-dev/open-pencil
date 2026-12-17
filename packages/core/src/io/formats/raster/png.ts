import type { TileWorldBounds } from '#core/canvas/renderer/tiles/geometry'

interface SyncZlib {
  deflateSync(data: Uint8Array, options?: { level?: number }): Uint8Array
}

type ProcessWithBuiltinModule = {
  getBuiltinModule?: (id: string) => unknown
}

let zlib: SyncZlib | null | undefined

/**
 * Node's native deflate, reached without a static `node:zlib` import so browser bundles never
 * resolve it; null where the host has no synchronous zlib, and callers encode through CanvasKit.
 */
function syncZlib(): SyncZlib | null {
  if (zlib !== undefined) return zlib
  const proc = (globalThis as { process?: ProcessWithBuiltinModule }).process
  const builtin = proc?.getBuiltinModule?.('node:zlib') as Partial<SyncZlib> | undefined
  zlib = typeof builtin?.deflateSync === 'function' ? (builtin as SyncZlib) : null
  return zlib
}

/** Whether this host has a fast synchronous PNG encoder; otherwise callers use CanvasKit. */
export function canEncodePNG(): boolean {
  return syncZlib() !== null
}

const PNG_SIGNATURE = Uint8Array.of(137, 80, 78, 71, 13, 10, 26, 10)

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
function chooseFilter(rgba: Uint8Array, width: number, crop: TileWorldBounds): number {
  const rowBytes = (crop.maxX - crop.minX) * 4
  const outHeight = crop.maxY - crop.minY
  const samples = Math.min(outHeight, 16)
  let best = NONE
  let bestCost = Number.POSITIVE_INFINITY
  for (const filter of [NONE, SUB, UP]) {
    let cost = 0
    for (let sample = 0; sample < samples; sample++) {
      const y =
        crop.minY + (samples === 1 ? 0 : Math.floor((sample * (outHeight - 1)) / (samples - 1)))
      const row = y * width * 4 + crop.minX * 4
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
  stride: number,
  rowBytes: number,
  minX: number,
  minY: number,
  outHeight: number,
  filter: number
): Uint8Array {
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

/**
 * Encodes unpremultiplied 8-bit RGBA pixels as a lossless sRGB PNG, cropped to `crop` when
 * given; null when the host has no synchronous zlib, or the size or pixels are invalid.
 */
export function encodePNG(
  rgba: Uint8Array,
  width: number,
  height: number,
  crop?: TileWorldBounds
): Uint8Array<ArrayBuffer> | null {
  const deflate = syncZlib()
  if (!deflate) return null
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
    rgba.length < width * height * 4
  ) {
    return null
  }

  const stride = width * 4
  const rowBytes = outWidth * 4
  const filter = chooseFilter(rgba, width, {
    minX,
    minY,
    maxX: minX + outWidth,
    maxY: minY + outHeight
  })
  const filtered = filterRows(rgba, stride, rowBytes, minX, minY, outHeight, filter)
  const compressed = deflate.deflateSync(filtered, { level: 6 })

  const header = new Uint8Array(13)
  const headerView = new DataView(header.buffer)
  headerView.setUint32(0, outWidth)
  headerView.setUint32(4, outHeight)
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
