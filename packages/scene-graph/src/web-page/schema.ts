import * as v from 'valibot'

import { lazySchema } from '../lazy-schema'

/** The web page a frame shows, as importing it from its address laid it out. */
export const webPageSchema = lazySchema(() => {
  /** A window length a page was laid out at, in CSS pixels. */
  const windowLengthSchema = v.pipe(v.number(), v.integer(), v.minValue(1), v.maxValue(100_000))

  return v.object({
    /** Where the page was read from: after any redirect, an `http:` or `https:` address. */
    url: v.pipe(
      v.string(),
      v.check((url) => URL.canParse(url) && /^https?:$/.test(new URL(url).protocol))
    ),
    viewport: v.object({ width: windowLengthSchema, height: windowLengthSchema })
  })
})

export type WebPage = v.InferOutput<typeof webPageSchema>
