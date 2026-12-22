import { afterAll, describe, expect, test } from 'bun:test'

import { unzlibSync } from 'fflate'

import { getCanvasKit } from '@open-pencil/core/canvaskit'
import {
  createCanvasKitRasterCodec,
  renderCover,
  renderCoverAsync,
  renderNodesToImage,
  renderNodesToImageAsync,
  renderThumbnail,
  renderThumbnailAsync,
  type RGBAImage
} from '@open-pencil/core/io/formats/raster'
import { SceneGraph, type ColorProfile } from '@open-pencil/scene-graph'
import { expectDefined } from '@open-pencil/test-support/assert'

import { SkiaRenderer } from '#core/canvas/renderer/skia'
import { encodePNG, encodePNGAsync, encodePremulPNGAsync } from '#core/io/formats/raster/png'
import {
  assemblePNG,
  deflateWithCompressionStream,
  filterPNGRows,
  premultipliedUnpremultiplyTable,
  resolvePNGCrop,
  transparentCrop,
  unpremultiplyPixels
} from '#core/io/formats/raster/png/encode'

const ck = await getCanvasKit()
const codec = createCanvasKitRasterCodec(ck)
const renderer = new SkiaRenderer(ck, expectDefined(ck.MakeSurface(1, 1), 'surface'))
afterAll(() => renderer.destroy())

function gradient(width: number, height: number): RGBAImage {
  const data = new Uint8Array(width * height * 4)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const offset = (y * width + x) * 4
      data[offset] = (x * 7 + y) & 0xff
      data[offset + 1] = (y * 5) & 0xff
      data[offset + 2] = (x ^ y) & 0xff
      if (x < width / 3) data[offset + 3] = 0
      else if (x < (width * 2) / 3) data[offset + 3] = 128
      else data[offset + 3] = 255
    }
  }
  return { width, height, data }
}

function decoded(png: Uint8Array): RGBAImage {
  return expectDefined(codec.decode(png), 'decoded PNG')
}

function idat(png: Uint8Array): Uint8Array {
  const view = new DataView(png.buffer, png.byteOffset, png.byteLength)
  const parts: Uint8Array[] = []
  let offset = 8
  while (offset + 12 <= png.length) {
    const length = view.getUint32(offset)
    const type = String.fromCharCode(
      png[offset + 4],
      png[offset + 5],
      png[offset + 6],
      png[offset + 7]
    )
    if (type === 'IDAT') parts.push(png.subarray(offset + 8, offset + 8 + length))
    offset += 12 + length
  }
  const joined = new Uint8Array(parts.reduce((total, part) => total + part.length, 0))
  let position = 0
  for (const part of parts) {
    joined.set(part, position)
    position += part.length
  }
  return joined
}

function ellipseDocument(space: ColorProfile) {
  const graph = new SceneGraph()
  graph.documentColorSpace = space
  const page = graph.getPages()[0]
  const ellipse = graph.createNode('ELLIPSE', page.id, {
    width: 37,
    height: 23,
    opacity: 0.6,
    fills: [{ type: 'SOLID', color: { r: 0.9, g: 0.2, b: 0.4, a: 1 }, opacity: 1, visible: true }]
  })
  return { graph, pageId: page.id, nodeIds: [ellipse.id] }
}

describe('async PNG encoding', () => {
  test('matches the sync encoder and keeps cropped pixels lossless', async () => {
    const image = gradient(53, 29)
    const crop = { minX: 4, minY: 3, maxX: 49, maxY: 26 }
    const sync = expectDefined(encodePNG(image.data, image.width, image.height, crop), 'sync PNG')
    const asyncBytes = expectDefined(
      await encodePNGAsync(image.data, image.width, image.height, crop),
      'async PNG'
    )

    // Source pixels with clear alpha have no defined colour after decode; compare both encodes
    // and an opaque crop against the source exactly.
    expect(decoded(asyncBytes).data).toEqual(decoded(sync).data)
    expect([decoded(asyncBytes).width, decoded(asyncBytes).height]).toEqual([45, 23])
    const opaque = gradient(24, 12)
    for (let index = 3; index < opaque.data.length; index += 4) opaque.data[index] = 255
    const opaqueBytes = expectDefined(
      await encodePNGAsync(opaque.data, opaque.width, opaque.height),
      'opaque PNG'
    )
    expect(decoded(opaqueBytes).data).toEqual(opaque.data)
  })

  test('CompressionStream produces an IDAT zlib stream that decodes losslessly', async () => {
    const image = gradient(37, 23)
    const crop = expectDefined(resolvePNGCrop(image.width, image.height, image.data.length), 'crop')
    const filtered = filterPNGRows(image.data, image.width, crop)
    const compressed = expectDefined(
      await deflateWithCompressionStream(filtered),
      'compressed stream'
    )
    expect(Array.from(unzlibSync(compressed))).toEqual(Array.from(filtered))

    const png = assemblePNG(crop, compressed)
    expect(Array.from(idat(png))).toEqual(Array.from(compressed))
    expect(decoded(png)).toEqual(image)
  })

  test('renders the same pixels as the sync export in sRGB and display-p3', async () => {
    for (const space of ['srgb', 'display-p3'] as const) {
      const { graph, pageId, nodeIds } = ellipseDocument(space)
      const options = { scale: 3, format: 'PNG' as const }
      const sync = expectDefined(
        renderNodesToImage(ck, renderer, graph, pageId, nodeIds, options),
        'sync render'
      )
      const asyncBytes = expectDefined(
        await renderNodesToImageAsync(ck, renderer, graph, pageId, nodeIds, options),
        'async render'
      )
      expect([decoded(asyncBytes).width, decoded(asyncBytes).height]).toEqual([
        decoded(sync).width,
        decoded(sync).height
      ])
      expect(decoded(asyncBytes).data).toEqual(decoded(sync).data)
    }
  })

  test('trims transparent margins like the sync export', async () => {
    const graph = new SceneGraph()
    const page = graph.getPages()[0]
    const frame = graph.createNode('FRAME', page.id, {
      width: 40,
      height: 40,
      fills: []
    })
    graph.createNode('RECTANGLE', frame.id, {
      x: 12,
      y: 14,
      width: 8,
      height: 6,
      fills: [{ type: 'SOLID', color: { r: 1, g: 0.2, b: 0.1, a: 1 }, opacity: 1, visible: true }]
    })
    const options = { scale: 1, format: 'PNG' as const, trimTransparent: true }
    const sync = expectDefined(
      renderNodesToImage(ck, renderer, graph, page.id, [frame.id], options),
      'sync trimmed PNG'
    )
    const asyncBytes = expectDefined(
      await renderNodesToImageAsync(ck, renderer, graph, page.id, [frame.id], options),
      'async trimmed PNG'
    )
    expect(decoded(asyncBytes).data).toEqual(decoded(sync).data)
    expect([decoded(asyncBytes).width, decoded(asyncBytes).height]).toEqual([8, 6])
  })

  test('renders thumbnails and covers to the same pixels as the sync path', async () => {
    const { graph, pageId, nodeIds } = ellipseDocument('srgb')
    for (const [sync, asyncBytes] of [
      [
        renderThumbnail(ck, renderer, graph, pageId, 80, 60),
        await renderThumbnailAsync(ck, renderer, graph, pageId, 80, 60)
      ],
      [
        renderCover(ck, renderer, graph, pageId, 80, 60, nodeIds),
        await renderCoverAsync(ck, renderer, graph, pageId, 80, 60, nodeIds)
      ]
    ] as const) {
      const syncImage = decoded(expectDefined(sync, 'sync thumbnail'))
      const asyncImage = decoded(expectDefined(asyncBytes, 'async thumbnail'))
      expect(asyncImage.width).toBe(syncImage.width)
      expect(asyncImage.height).toBe(syncImage.height)
      expect(asyncImage.data).toEqual(syncImage.data)
    }
  })

  test('straightens premultiplied pixels in the worker exactly as readPixels does', async () => {
    const width = 256
    const height = 256
    const pixels = ck.Malloc(Uint8Array, width * height * 4)
    const premul = expectDefined(pixels.toTypedArray(), 'premul buffer')
    for (let a = 0; a < 256; a++) {
      for (let c = 0; c < 256; c++) {
        const value = a === 0 ? 0 : c
        const offset = (a * width + c) * 4
        premul[offset] = value
        premul[offset + 1] = value
        premul[offset + 2] = value
        premul[offset + 3] = a
      }
    }
    const imageInfo = (alphaType: 'Premul' | 'Unpremul') => ({
      width,
      height,
      alphaType: ck.AlphaType[alphaType],
      colorType: ck.ColorType.RGBA_8888,
      colorSpace: ck.ColorSpace.SRGB
    })
    const surface = expectDefined(
      ck.MakeRasterDirectSurface(imageInfo('Premul'), pixels, width * 4),
      'raster surface'
    )
    try {
      const expected = expectDefined(
        surface.getCanvas().readPixels(0, 0, imageInfo('Unpremul')),
        'straight pixels'
      )
      if (!(expected instanceof Uint8Array)) throw new Error('RGBA_8888 reads back as bytes')
      const actual = new Uint8Array(premul.length)
      actual.set(premul)
      unpremultiplyPixels(actual, premultipliedUnpremultiplyTable())
      expect(Array.from(actual)).toEqual(Array.from(expected))
    } finally {
      surface.dispose()
      ck.Free(pixels)
    }
  })

  test('encodes premultiplied pixels through the async worker as the sync encoder does', async () => {
    const width = 48
    const height = 32
    const surface = expectDefined(ck.MakeSurface(width, height), 'surface')
    const unpremultiplied = (() => {
      try {
        const canvas = surface.getCanvas()
        canvas.clear(ck.TRANSPARENT)
        const paint = new ck.Paint()
        paint.setColor(ck.Color4f(0.9, 0.2, 0.4, 0.6))
        canvas.drawRect(ck.XYWHRect(9, 7, 21, 13), paint)
        paint.delete()
        surface.flush()
        return expectDefined(
          canvas.readPixels(0, 0, {
            width,
            height,
            alphaType: ck.AlphaType.Unpremul,
            colorType: ck.ColorType.RGBA_8888,
            colorSpace: ck.ColorSpace.SRGB
          }),
          'straight pixels'
        )
      } finally {
        surface.delete()
      }
    })()
    // Draw the same pixels premultiplied for the encoder input.
    const premul = new Uint8Array(unpremultiplied.length)
    for (let i = 0; i < premul.length; i += 4) {
      const a = unpremultiplied[i + 3] / 255
      premul[i] = Math.round(unpremultiplied[i] * a)
      premul[i + 1] = Math.round(unpremultiplied[i + 1] * a)
      premul[i + 2] = Math.round(unpremultiplied[i + 2] * a)
      premul[i + 3] = unpremultiplied[i + 3]
    }
    const table = premultipliedUnpremultiplyTable()
    const straight = Uint8Array.from(premul)
    unpremultiplyPixels(straight, table)
    const png = expectDefined(
      await encodePremulPNGAsync(premul.slice(), width, height),
      'premultiplied PNG'
    )
    expect(decoded(png)).toEqual({ width, height, data: straight })

    const crop = transparentCrop(straight, width, height)
    expect(crop).toEqual({ minX: 9, minY: 7, maxX: 30, maxY: 20 })
    const trimmed = expectDefined(
      await encodePremulPNGAsync(premul.slice(), width, height, true),
      'trimmed premultiplied PNG'
    )
    const decodedTrimmed = decoded(trimmed)
    expect([decodedTrimmed.width, decodedTrimmed.height]).toEqual([21, 13])
    const syncTrimmed = expectDefined(encodePNG(straight, width, height, crop), 'sync trimmed PNG')
    expect(decodedTrimmed.data).toEqual(decoded(syncTrimmed).data)
  })
})
