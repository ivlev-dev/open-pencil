/**
 * A Cloud client whose HTTP code loads on first use, so a page that only reads local Cloud state
 * does not download the client until it talks to a server. `properties` holds synchronous values
 * the client exposes beside its methods, such as a model base URL.
 */
export function lazyCloudClient<T extends object>(
  load: () => Promise<T>,
  properties: Partial<T> = {}
): T {
  let loaded: Promise<T> | undefined
  const resolve = () => (loaded ??= load())
  const target = properties as T
  return new Proxy(target, {
    get(object, property) {
      if (typeof property !== 'string') return undefined
      if (Object.hasOwn(object, property)) return Reflect.get(object, property)
      return (...args: unknown[]) =>
        resolve().then((client) => {
          const member: unknown = Reflect.get(client, property)
          if (typeof member !== 'function') return member
          return Reflect.apply(member as (...callArgs: unknown[]) => unknown, client, args)
        })
    }
  })
}

interface CloudAPIErrorLike extends Error {
  status: number
  code?: string
}

/** Whether a thrown value is Cloud's API error, without loading the client to check its class. */
export function isCloudAPIError(error: unknown): error is CloudAPIErrorLike {
  return error instanceof Error && error.name === 'CloudAPIError'
}
