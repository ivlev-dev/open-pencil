import { toError } from '@open-pencil/std/errors'

import type { TileWorldBounds } from '#core/canvas/renderer/tiles/geometry'

import {
  assemblePNG,
  deflateWithCompressionStream,
  filterPNGRows,
  premultipliedUnpremultiplyTable,
  resolvePNGCrop,
  transparentCrop,
  unpremultiplyPixels,
  type PNGCrop,
  type PNGWorkerRequest,
  type PNGWorkerResponse
} from './png/encode'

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

/**
 * Whether this host can encode a PNG without CanvasKit, synchronously or asynchronously. Browsers
 * compress through CompressionStream in a worker, off the main thread.
 */
export function canEncodePNGAsync(): boolean {
  return syncZlib() !== null || typeof CompressionStream === 'function'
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
  const resolved = resolvePNGCrop(width, height, rgba.length, crop)
  if (!resolved) return null
  const compressed = deflate.deflateSync(filterPNGRows(rgba, width, resolved), { level: 6 })
  return assemblePNG(resolved, compressed)
}

interface WorkerRequest {
  resolve: (bytes: Uint8Array<ArrayBuffer>) => void
  reject: (error: Error) => void
}

let pngWorker: Worker | null = null
let pngWorkerUnavailable = false
let nextWorkerRequest = 1
const workerRequests = new Map<number, WorkerRequest>()

function failWorker(reason: Error): void {
  pngWorkerUnavailable = true
  const current = pngWorker
  pngWorker = null
  current?.terminate()
  for (const request of workerRequests.values()) request.reject(reason)
  workerRequests.clear()
}

function startWorker(): Worker | null {
  if (pngWorker) return pngWorker
  if (pngWorkerUnavailable || typeof Worker === 'undefined') return null
  try {
    const worker = new Worker(new URL('./png/worker.js', import.meta.url), { type: 'module' })
    worker.onmessage = (event: MessageEvent<PNGWorkerResponse>) => {
      const { id, png, error } = event.data
      const request = workerRequests.get(id)
      if (!request) return
      workerRequests.delete(id)
      if (png) request.resolve(new Uint8Array(png))
      else request.reject(new Error(error ?? 'PNG worker failed'))
    }
    worker.onerror = (event) => failWorker(new Error(event.message || 'PNG worker failed'))
    worker.onmessageerror = () => failWorker(new Error('PNG worker message failed'))
    pngWorker = worker
    return worker
  } catch {
    pngWorkerUnavailable = true
    return null
  }
}

function encodePNGInWorker(
  rgba: Uint8Array,
  width: number,
  crop: PNGCrop
): Promise<Uint8Array<ArrayBuffer>> | null {
  const worker = startWorker()
  if (!worker) return null
  const id = nextWorkerRequest++
  // The worker takes ownership of its copy; the caller keeps its pixels.
  const copy = rgba.slice()
  return new Promise((resolve, reject) => {
    workerRequests.set(id, { resolve, reject })
    try {
      worker.postMessage({ id, rgba: copy, width, crop } satisfies PNGWorkerRequest, [copy.buffer])
    } catch (error) {
      workerRequests.delete(id)
      reject(toError(error))
    }
  })
}

/**
 * Encodes unpremultiplied 8-bit RGBA pixels as a lossless sRGB PNG without holding the main thread
 * during compression. Node uses its synchronous zlib; browsers filter and compress in a worker
 * with CompressionStream, falling back to the main thread's stream, then to CanvasKit at the
 * caller when this returns null.
 */
export async function encodePNGAsync(
  rgba: Uint8Array,
  width: number,
  height: number,
  crop?: TileWorldBounds
): Promise<Uint8Array<ArrayBuffer> | null> {
  if (syncZlib()) return encodePNG(rgba, width, height, crop)
  if (typeof CompressionStream !== 'function') return null
  const resolved = resolvePNGCrop(width, height, rgba.length, crop)
  if (!resolved) return null

  if (typeof Worker !== 'undefined') {
    try {
      const pending = encodePNGInWorker(rgba, width, resolved)
      if (pending) return await pending
    } catch (error) {
      // The worker is gone or refused the encode; the stream on this thread still finishes it.
      failWorker(toError(error))
    }
  }

  try {
    const filtered = filterPNGRows(rgba, width, resolved)
    const compressed = await deflateWithCompressionStream(filtered)
    return assemblePNG(resolved, compressed)
  } catch {
    return null
  }
}

function encodePremulInWorker(
  premul: Uint8Array,
  width: number,
  height: number,
  trimTransparent: boolean
): Promise<Uint8Array<ArrayBuffer>> | null {
  const worker = startWorker()
  if (!worker) return null
  const id = nextWorkerRequest++
  return new Promise((resolve, reject) => {
    workerRequests.set(id, { resolve, reject })
    try {
      // The worker takes ownership of the pixels, so the buffer transfers without a copy.
      worker.postMessage(
        {
          id,
          rgba: premul,
          width,
          height,
          premultiplied: true,
          trimTransparent
        } satisfies PNGWorkerRequest,
        [premul.buffer as ArrayBuffer]
      )
    } catch (error) {
      workerRequests.delete(id)
      reject(toError(error))
    }
  })
}

/**
 * Encodes premultiplied sRGB RGBA pixels as a lossless PNG without holding the main thread on
 * unpremultiplication or compression: the worker straightens alpha, trims and compresses. Takes
 * ownership of `premul`, whose buffer transfers to the worker. Null when this host has neither a
 * worker nor a compression stream; callers then fall back to CanvasKit.
 */
export async function encodePremulPNGAsync(
  premul: Uint8Array,
  width: number,
  height: number,
  trimTransparent = false
): Promise<Uint8Array<ArrayBuffer> | null> {
  if (typeof CompressionStream !== 'function') return null
  if (typeof Worker !== 'undefined') {
    try {
      const pending = encodePremulInWorker(premul, width, height, trimTransparent)
      if (pending) return await pending
    } catch (error) {
      failWorker(toError(error))
      // The transferred pixels went with the worker; the caller draws again instead.
      if (premul.byteLength === 0) return null
    }
  }
  if (premul.byteLength === 0) return null
  try {
    const pixels = premul.slice()
    unpremultiplyPixels(pixels, premultipliedUnpremultiplyTable())
    const crop = trimTransparent ? transparentCrop(pixels, width, height) : undefined
    const resolved = resolvePNGCrop(width, height, pixels.length, crop)
    if (!resolved) return null
    const filtered = filterPNGRows(pixels, width, resolved)
    const compressed = await deflateWithCompressionStream(filtered)
    return assemblePNG(resolved, compressed)
  } catch {
    return null
  }
}
