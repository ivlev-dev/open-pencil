/** A key's value before the first write a recorder saw, or that it had none. */
export type Prior<V> = { had: true; value: V } | { had: false }

const NO_PRIOR: Prior<never> = { had: false }

/**
 * Replaces the map's `set` and `delete` with wrappers that call `before` with their key, then
 * the methods they replaced, until the returned function puts those back. Specialized per method
 * so a page load's many writes allocate no argument array on the way.
 */
export function recordMapWrites<K, V>(map: Map<K, V>) {
  const prior = new Map<K, Prior<V>>()
  const setDescriptor = Object.getOwnPropertyDescriptor(map, 'set')
  const deleteDescriptor = Object.getOwnPropertyDescriptor(map, 'delete')
  const previousSet = map.set.bind(map)
  const previousDelete = map.delete.bind(map)
  const before = (key: K): void => {
    if (prior.has(key)) return
    prior.set(key, map.has(key) ? { had: true, value: map.get(key) as V } : NO_PRIOR)
  }
  Object.defineProperty(map, 'set', {
    configurable: true,
    value(key: K, value: V): Map<K, V> {
      before(key)
      return previousSet(key, value)
    }
  })
  Object.defineProperty(map, 'delete', {
    configurable: true,
    value(key: K): boolean {
      before(key)
      return previousDelete(key)
    }
  })
  return {
    prior,
    stop: () => {
      if (setDescriptor) Object.defineProperty(map, 'set', setDescriptor)
      else Reflect.deleteProperty(map, 'set')
      if (deleteDescriptor) Object.defineProperty(map, 'delete', deleteDescriptor)
      else Reflect.deleteProperty(map, 'delete')
    },
    /** The keys the writes added, which the map did not hold before. */
    added: (): K[] => {
      const added: K[] = []
      for (const [key, before] of prior) if (!before.had) added.push(key)
      return added
    },
    undo: () => {
      for (const [key, before] of prior)
        if (before.had) Map.prototype.set.call(map, key, (before as { value: V }).value)
        else Map.prototype.delete.call(map, key)
    }
  }
}

/** `recordMapWrites` for a set. */
export function recordSetWrites<T>(set: Set<T>) {
  const prior = new Map<T, boolean>()
  const addDescriptor = Object.getOwnPropertyDescriptor(set, 'add')
  const deleteDescriptor = Object.getOwnPropertyDescriptor(set, 'delete')
  const previousAdd = set.add.bind(set)
  const previousDelete = set.delete.bind(set)
  const before = (value: T): void => {
    if (!prior.has(value)) prior.set(value, set.has(value))
  }
  Object.defineProperty(set, 'add', {
    configurable: true,
    value(value: T): Set<T> {
      before(value)
      return previousAdd(value)
    }
  })
  Object.defineProperty(set, 'delete', {
    configurable: true,
    value(value: T): boolean {
      before(value)
      return previousDelete(value)
    }
  })
  return {
    stop: () => {
      if (addDescriptor) Object.defineProperty(set, 'add', addDescriptor)
      else Reflect.deleteProperty(set, 'add')
      if (deleteDescriptor) Object.defineProperty(set, 'delete', deleteDescriptor)
      else Reflect.deleteProperty(set, 'delete')
    },
    undo: () => {
      for (const [value, had] of prior)
        if (had) Set.prototype.add.call(set, value)
        else Set.prototype.delete.call(set, value)
    }
  }
}
