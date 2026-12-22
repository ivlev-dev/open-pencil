import type { Canvas, CanvasKit, MallocObj, Surface } from '@open-pencil/canvaskit'
import type { ColorProfile, SceneGraph } from '@open-pencil/scene-graph'
import Matrix from '@open-pencil/scene-graph/matrix'

import type { SkiaRenderer } from '#core/canvas'
import { drawingExport } from '#core/canvas/images/exporting'
import { drawAtDetail, smallestSingularValue } from '#core/canvas/images/sampling'
import type { SupersampledOutput } from '#core/canvas/images/state'
import { withExportPatternTiles } from '#core/canvas/patterns/tiles'
import { documentImageInfo, skColorSpace } from '#core/canvas/renderer/colors'
import type { RenderOverlays } from '#core/canvas/renderer/types'

import { ckImageFormat, type RGBAImage } from './pixels'
import {
  canEncodePNG,
  canEncodePNGAsync,
  encodePNG,
  encodePNGAsync,
  encodePremulPNGAsync
} from './png'
import {
  alphaBoundsOf,
  premultipliedUnpremultiplyTable,
  shouldTrimAlphaBounds,
  unpremultiplyPixels
} from './png/encode'
import type { ExportFormat } from './render'

/**
 * The most pixels a raster export holds: 8192 by 8192, 256 MB of RGBA. Larger images would
 * exhaust the renderer's memory, so they are refused rather than attempted.
 */
export const MAX_RASTER_PIXELS = 8192 * 8192

/**
 * Images up to about 640 × 625 pixels are drawn at twice their size and scaled down, which gives
 * the edges Figma's exports have and the small raster snapshots compare against; larger exports
 * and thumbnails draw at their own resolution for speed.
 */
export const SUPERSAMPLED_EXPORT_PIXELS = 400_000

/** Why an image of `width` by `height` pixels is too big to export, or null when it is not. */
export function oversizedRaster(width: number, height: number): string | null {
  if (width * height <= MAX_RASTER_PIXELS) return null
  return `An image can hold at most ${MAX_RASTER_PIXELS} pixels; this one would be ${width} by ${height}`
}

/** What a raster module draws: a page of `graph`, placed on the image by `setup`. */
export interface RasterTarget {
  graph: SceneGraph
  pageId: string
  width: number
  height: number
  setup: (canvas: Canvas) => void
  /** The profile the image is in; the document's own unless given. */
  colorSpace?: ColorProfile
  /** What the canvas draws over the document, such as the layers a timeline animates. */
  overlays?: RenderOverlays
  /** Draw at this multiple of the image size and average down; 2 for small images, 1 for large. */
  supersample?: number
}

export interface RasterEncoding {
  format: ExportFormat
  quality: number
  trimTransparent?: boolean
}

/** Unpremultiplied RGBA pixels in `colorSpace`, row-major with no padding. */
export interface RasterPixels extends RGBAImage {
  colorSpace: ColorProfile
}

/** Draws `target` and encodes it as `encoding` says; for the raster modules here. */
export function renderToBytes(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  target: RasterTarget,
  encoding: RasterEncoding
): Uint8Array<ArrayBuffer> | null {
  const colorSpace = target.colorSpace ?? target.graph.documentColorSpace
  return drawRaster(ck, renderer, target, (surface) =>
    encodeSurface(ck, surface, target.width, target.height, encoding, colorSpace)
  )
}

/** An encode that starts synchronously while the raster surface is live and may finish later. */
export type RasterEncodeJob =
  | { kind: 'bytes'; bytes: Uint8Array<ArrayBuffer> | null }
  | { kind: 'encode'; encode: () => Promise<Uint8Array<ArrayBuffer> | null> }

/** Draws `target` and encodes it, leaving browser zlib compression off the main thread. */
export async function renderToBytesAsync(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  target: RasterTarget,
  encoding: RasterEncoding
): Promise<Uint8Array<ArrayBuffer> | null> {
  const job = drawRasterForEncoding(ck, renderer, target, encoding)
  if (!job) return null
  return job.kind === 'encode' ? job.encode() : job.bytes
}

/**
 * Draws `target` and returns either its encoded bytes or an async encode to await, so callers
 * can keep `withoutTextEdit` around only the synchronous drawing.
 */
export function drawRasterForEncoding(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  target: RasterTarget,
  encoding: RasterEncoding
): RasterEncodeJob | null {
  const colorSpace = target.colorSpace ?? target.graph.documentColorSpace
  return drawRaster(ck, renderer, target, (surface, raw): RasterEncodeJob => {
    if (encoding.format === 'PNG' && colorSpace === 'srgb' && canEncodePNGAsync()) {
      // Browsers have no synchronous deflate, so the worker does the alpha straightening the
      // raster surface holds premultiplied, trimming, filtering, and compression off this thread.
      if (
        !canEncodePNG() &&
        typeof Worker !== 'undefined' &&
        typeof CompressionStream === 'function' &&
        raw.colorSpace === 'srgb'
      ) {
        const premul = new Uint8Array(raw.premul)
        return {
          kind: 'encode',
          encode: async () => {
            const encoded = await encodePremulPNGAsync(
              premul,
              target.width,
              target.height,
              encoding.trimTransparent === true
            )
            // A worker that failed after taking the pixels leaves them to a fresh CanvasKit draw.
            return (
              encoded ??
              renderer.withoutTextEdit(() => renderToBytes(ck, renderer, target, encoding))
            )
          }
        }
      }
      const pixels = readSRGBPixels(ck, surface, target.width, target.height)
      if (!pixels) {
        return {
          kind: 'bytes',
          bytes: encodeSurface(ck, surface, target.width, target.height, encoding, colorSpace)
        }
      }
      const found = encoding.trimTransparent
        ? alphaBoundsOf(pixels, target.width, target.height)
        : null
      const alphaBounds =
        found && shouldTrimAlphaBounds(found, target.width, target.height) ? found : undefined
      return {
        kind: 'encode',
        encode: () => encodeSRGBPixelsPNGAsync(ck, pixels, target.width, target.height, alphaBounds)
      }
    }
    return {
      kind: 'bytes',
      bytes: encodeSurface(ck, surface, target.width, target.height, encoding, colorSpace)
    }
  })
}

/** Draws `target` and reads its pixels back without encoding them, to show them as they are. */
export function renderToPixels(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  target: RasterTarget
): RasterPixels | null {
  const { width, height } = target
  const colorSpace = target.colorSpace ?? target.graph.documentColorSpace
  return drawRaster(ck, renderer, target, (surface, raw) => {
    // sRGB pixels are already in the surface's color space: straighten them here rather than
    // paying Skia's readPixels conversion pass on the main thread.
    if (colorSpace === 'srgb' && raw.colorSpace === 'srgb') {
      const data = new Uint8Array(raw.premul)
      unpremultiplyPixels(data, premultipliedUnpremultiplyTable())
      return { width, height, data, colorSpace }
    }
    return readSurfacePixels(ck, surface, width, height, colorSpace)
  })
}

/** The pixels `surface` holds, unpremultiplied and in `colorSpace`; null when they cannot be read. */
export function readSurfacePixels(
  ck: CanvasKit,
  surface: Surface,
  width: number,
  height: number,
  colorSpace: ColorProfile
): RasterPixels | null {
  const data = surface.getCanvas().readPixels(0, 0, {
    alphaType: ck.AlphaType.Unpremul,
    colorType: ck.ColorType.RGBA_8888,
    colorSpace: skColorSpace(ck, colorSpace),
    width,
    height
  })
  // RGBA_8888 always reads back as bytes.
  return data instanceof Uint8Array ? { width, height, data, colorSpace } : null
}

function supersampledOutput(canvas: Canvas, renderScale: number): SupersampledOutput {
  const outputFromRender = Matrix.scaled(1 / renderScale, 1 / renderScale)
  return {
    outputFromWorld: Matrix.multiply(outputFromRender, canvas.getTotalMatrix()),
    renderScale
  }
}

/** Premultiplied RGBA pixels a raster surface drew, and the color space they are in. */
export interface RawSurfacePixels {
  width: number
  height: number
  colorSpace: ColorProfile
  /** Row-major premultiplied bytes backed by the surface; valid only during the read call. */
  premul: Uint8Array
}

/** Bytes of a Malloc'd buffer grown by `ck.Malloc(Uint8Array, length)`. */
function mallocBytes(pixels: MallocObj, length: number): Uint8Array {
  const bytes = pixels.subarray(0, length)
  if (!(bytes instanceof Uint8Array)) throw new Error('Malloc did not return bytes')
  return bytes
}

/**
 * Draws `target` onto a fresh raster surface, supersampled when it asks for it and fits, and hands
 * `read` the surface scaled down to the target's size; null when a surface cannot be made.
 */
function drawRaster<T>(
  ck: CanvasKit,
  renderer: SkiaRenderer,
  target: RasterTarget,
  read: (surface: Surface, raw: RawSurfacePixels) => T | null
): T | null {
  const { graph, pageId, width, height, setup, overlays } = target
  const oversized = oversizedRaster(width, height)
  if (oversized) throw new RangeError(oversized)
  const requested = Math.floor(
    target.supersample ?? (width * height <= SUPERSAMPLED_EXPORT_PIXELS ? 2 : 1)
  )
  const renderScale =
    requested > 1 && width * height * requested * requested <= MAX_RASTER_PIXELS ? requested : 1
  const renderWidth = width * renderScale
  const renderHeight = height * renderScale
  // The document's color space, as Figma exports a document: its colors blend in it, and the
  // image is tagged with it.
  const profile = graph.documentColorSpace
  const outputSpace = target.colorSpace ?? profile
  const pixels = ck.Malloc(Uint8Array, renderWidth * renderHeight * 4)
  const surface = ck.MakeRasterDirectSurface(
    documentImageInfo(ck, profile, renderWidth, renderHeight),
    pixels,
    renderWidth * 4
  )
  if (!surface) {
    ck.Free(pixels)
    return null
  }

  const drawnFor = renderer.images.supersampledOutput
  // Skia's legacy blitters draw a faded layer back with their own rounding, darker by up to a
  // level per nested layer; through the raster pipeline each layer rounds once.
  ck.setForceRasterPipelineBlitter(true)
  try {
    const canvas = surface.getCanvas()
    canvas.scale(renderScale, renderScale)
    setup(canvas)
    const output = supersampledOutput(canvas, renderScale)
    // The output mapping also tells image sampling where output pixels land, supersampled or not.
    renderer.images.supersampledOutput = output
    drawAtDetail(renderer, smallestSingularValue(output.outputFromWorld), () =>
      withExportPatternTiles(renderer, graph, () =>
        drawingExport(renderer.images, { canvas, rasterPixelsPerDeviceUnit: 1 }, () =>
          renderer.renderSceneToCanvas(canvas, graph, pageId, overlays)
        )
      )
    )
    surface.flush()

    // Nothing to scale down or convert: read the drawn surface as it is.
    if (renderScale === 1 && outputSpace === profile) {
      return read(surface, {
        width: renderWidth,
        height: renderHeight,
        colorSpace: profile,
        premul: mallocBytes(pixels, renderWidth * renderHeight * 4)
      })
    }

    const highResImage = surface.makeImageSnapshot()
    const downsamplePixels = ck.Malloc(Uint8Array, width * height * 4)
    // Colors blend in the document's profile; the image is converted into the one asked for.
    const downsampleSurface = ck.MakeRasterDirectSurface(
      documentImageInfo(ck, outputSpace, width, height),
      downsamplePixels,
      width * 4
    )
    if (!downsampleSurface) {
      ck.Free(downsamplePixels)
      highResImage.delete()
      return null
    }
    try {
      const downsampleCanvas = downsampleSurface.getCanvas()
      downsampleCanvas.clear(ck.TRANSPARENT)
      downsampleCanvas.drawImageRectOptions(
        highResImage,
        ck.LTRBRect(0, 0, renderWidth, renderHeight),
        ck.LTRBRect(0, 0, width, height),
        renderScale === 1 ? ck.FilterMode.Nearest : ck.FilterMode.Linear,
        ck.MipmapMode.None,
        null
      )
      downsampleSurface.flush()
      highResImage.delete()
      return read(downsampleSurface, {
        width,
        height,
        colorSpace: outputSpace,
        premul: mallocBytes(downsamplePixels, width * height * 4)
      })
    } finally {
      downsampleSurface.dispose()
      ck.Free(downsamplePixels)
    }
  } finally {
    ck.setForceRasterPipelineBlitter(false)
    renderer.images.supersampledOutput = drawnFor
    surface.dispose()
    ck.Free(pixels)
  }
}

function encodeSurface(
  ck: CanvasKit,
  surface: Surface,
  width: number,
  height: number,
  { format, quality, trimTransparent = false }: RasterEncoding,
  colorSpace: ColorProfile
): Uint8Array<ArrayBuffer> | null {
  if (format === 'PNG' && colorSpace === 'srgb' && canEncodePNG()) {
    const fast = encodeSRGBPNG(ck, surface, width, height, trimTransparent)
    if (fast) return fast
  }
  const foundAlphaBounds = trimTransparent
    ? findAlphaBounds(ck, surface.getCanvas(), width, height)
    : null
  const alphaBounds =
    foundAlphaBounds && shouldTrimAlphaBounds(foundAlphaBounds, width, height)
      ? foundAlphaBounds
      : null
  const image = alphaBounds
    ? surface.makeImageSnapshot([
        alphaBounds.minX,
        alphaBounds.minY,
        alphaBounds.maxX,
        alphaBounds.maxY
      ])
    : surface.makeImageSnapshot()
  try {
    const encoded = image.encodeToBytes(ckImageFormat(ck, format), quality)
    return encoded ? new Uint8Array(encoded) : null
  } finally {
    image.delete()
  }
}

function readSRGBPixels(
  ck: CanvasKit,
  surface: Surface,
  width: number,
  height: number
): Uint8Array | null {
  const pixels = surface.getCanvas().readPixels(0, 0, {
    alphaType: ck.AlphaType.Unpremul,
    colorType: ck.ColorType.RGBA_8888,
    colorSpace: ck.ColorSpace.SRGB,
    width,
    height
  })
  return pixels instanceof Uint8Array ? pixels : null
}

function encodeSRGBPNG(
  ck: CanvasKit,
  surface: Surface,
  width: number,
  height: number,
  trimTransparent: boolean
): Uint8Array<ArrayBuffer> | null {
  const pixels = readSRGBPixels(ck, surface, width, height)
  if (!pixels) return null
  const found = trimTransparent ? alphaBoundsOf(pixels, width, height) : null
  const alphaBounds = found && shouldTrimAlphaBounds(found, width, height) ? found : undefined
  return encodePNG(pixels, width, height, alphaBounds)
}

/**
 * The async browser PNG path: pixels are already read, so compression and chunk assembly happen
 * in a worker; CanvasKit encodes the same pixels if no stream is available.
 */
export async function encodeSRGBPixelsPNGAsync(
  ck: CanvasKit,
  pixels: Uint8Array,
  width: number,
  height: number,
  alphaBounds?: TileBounds
): Promise<Uint8Array<ArrayBuffer> | null> {
  const encoded = await encodePNGAsync(pixels, width, height, alphaBounds)
  if (encoded) return encoded
  return encodePixelsWithCanvasKit(ck, pixels, width, height, alphaBounds)
}

type TileBounds = NonNullable<ReturnType<typeof alphaBoundsOf>>

function croppedPixels(
  pixels: Uint8Array,
  width: number,
  bounds: TileBounds
): { data: Uint8Array; width: number; height: number } {
  const cropWidth = bounds.maxX - bounds.minX
  const cropHeight = bounds.maxY - bounds.minY
  const data = new Uint8Array(cropWidth * cropHeight * 4)
  for (let y = 0; y < cropHeight; y++) {
    const source = ((bounds.minY + y) * width + bounds.minX) * 4
    data.set(pixels.subarray(source, source + cropWidth * 4), y * cropWidth * 4)
  }
  return { data, width: cropWidth, height: cropHeight }
}

function encodePixelsWithCanvasKit(
  ck: CanvasKit,
  pixels: Uint8Array,
  width: number,
  height: number,
  bounds?: TileBounds
): Uint8Array<ArrayBuffer> | null {
  const source = bounds ? croppedPixels(pixels, width, bounds) : { data: pixels, width, height }
  const image = ck.MakeImage(
    {
      alphaType: ck.AlphaType.Unpremul,
      colorType: ck.ColorType.RGBA_8888,
      colorSpace: ck.ColorSpace.SRGB,
      width: source.width,
      height: source.height
    },
    source.data,
    source.width * 4
  )
  if (!image) return null
  try {
    const encoded = image.encodeToBytes(ck.ImageFormat.PNG, 100)
    return encoded ? new Uint8Array(encoded) : null
  } finally {
    image.delete()
  }
}

function findAlphaBounds(ck: CanvasKit, canvas: Canvas, width: number, height: number) {
  const pixels = canvas.readPixels(0, 0, {
    alphaType: ck.AlphaType.Unpremul,
    colorType: ck.ColorType.RGBA_8888,
    colorSpace: ck.ColorSpace.SRGB,
    width,
    height
  })
  if (!(pixels instanceof Uint8Array)) return null
  return alphaBoundsOf(pixels, width, height)
}
