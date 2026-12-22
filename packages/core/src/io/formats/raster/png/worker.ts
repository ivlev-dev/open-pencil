import { errorMessage } from '@open-pencil/std/errors'

import {
  alphaBoundsOf,
  assemblePNG,
  deflateWithCompressionStream,
  filterPNGRows,
  premultipliedUnpremultiplyTable,
  resolvePNGCrop,
  shouldTrimAlphaBounds,
  unpremultiplyPixels,
  type PNGWorkerRequest,
  type PNGWorkerResponse
} from './encode'

/** Workers post with transfer; Reflect keeps the DOM Window typings of `self` out of the call. */
function reply(message: PNGWorkerResponse, transfer?: Transferable[]): void {
  const args = transfer ? [message, { transfer }] : [message]
  Reflect.apply(self.postMessage, self, args)
}

/** Filters and compresses PNG pixels away from the page's main thread. */
self.onmessage = async (event: MessageEvent<PNGWorkerRequest>) => {
  const { id, rgba, width, height, crop: requested, premultiplied, trimTransparent } = event.data
  try {
    let crop = requested
    if (premultiplied) {
      if (height === undefined) throw new Error('Premultiplied PNG pixels need a height')
      unpremultiplyPixels(rgba, premultipliedUnpremultiplyTable())
      const bounds = trimTransparent ? alphaBoundsOf(rgba, width, height) : null
      const trimmed = bounds && shouldTrimAlphaBounds(bounds, width, height) ? bounds : undefined
      const resolved = resolvePNGCrop(width, height, rgba.length, trimmed)
      if (!resolved) throw new Error('Invalid PNG pixel buffer')
      crop = resolved
    }
    if (!crop) throw new Error('PNG worker needs a crop')
    const filtered = filterPNGRows(rgba, width, crop)
    const compressed = await deflateWithCompressionStream(filtered)
    const png = assemblePNG(crop, compressed)
    reply({ id, png: png.buffer }, [png.buffer])
  } catch (error) {
    reply({ id, error: errorMessage(error) })
  }
}
