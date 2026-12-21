import { errorMessage } from '@open-pencil/std/errors'

import {
  assemblePNG,
  deflateWithCompressionStream,
  filterPNGRows,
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
  const { id, rgba, width, crop } = event.data
  try {
    const filtered = filterPNGRows(rgba, width, crop)
    const compressed = await deflateWithCompressionStream(filtered)
    const png = assemblePNG(crop, compressed)
    reply({ id, png: png.buffer }, [png.buffer])
  } catch (error) {
    reply({ id, error: errorMessage(error) })
  }
}
