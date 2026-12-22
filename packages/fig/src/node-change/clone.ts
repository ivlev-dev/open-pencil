/** Plain Kiwi data: an object literal, so its own keys can be copied directly. */
function isPlainData(value: object): value is Record<string, unknown> {
  return Object.getPrototypeOf(value) === Object.prototype
}

function cloneValue(value: unknown): unknown {
  if (value === null || typeof value !== 'object') return value
  if (Array.isArray(value)) {
    const copy = value.slice()
    for (let i = 0; i < copy.length; i++) {
      const entry: unknown = copy[i]
      if (entry !== null && typeof entry === 'object') copy[i] = cloneValue(entry)
    }
    return copy
  }
  // Byte buffers and anything else that is not plain data keep the structured algorithm.
  if (!isPlainData(value)) return structuredClone(value)
  const copy: Record<string, unknown> = {}
  for (const key in value) {
    if (!Object.hasOwn(value, key)) continue
    const entry = value[key]
    copy[key] = entry !== null && typeof entry === 'object' ? cloneValue(entry) : entry
  }
  return copy
}

/**
 * Deep-copy an archive record. The interpreter owes every occurrence a payload that shares
 * no mutable data with the archive, and records are plain Kiwi data, so copying them
 * directly is several times quicker than `structuredClone` — which was the largest single
 * cost of opening a page.
 */
export function cloneRecord<T>(value: T): T {
  return cloneValue(value) as T
}
