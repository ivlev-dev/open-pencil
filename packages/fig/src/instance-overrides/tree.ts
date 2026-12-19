/**
 * Tree traversal shared by source records and occurrences. Both trees have the same one
 * rule that matters for addressing: a search may pass through ordinary containers but never
 * implicitly into an instance, whose contents belong to another owner's scope.
 */
export interface TreeShape<T> {
  childrenOf(node: T): readonly T[]
  isInstance(node: T): boolean
}

export interface BoundedMatch<T> {
  count: number
  /** The single match, when exactly one exists. */
  match?: T
  /** The root-level node whose subtree holds that match. */
  top?: T
}

/**
 * Find nodes below `roots` through ordinary containers, never past an instance boundary.
 * A matched node ends its branch: what lies inside it is addressed by a further segment.
 */
export function findWithinBoundary<T>(
  roots: readonly T[],
  shape: TreeShape<T>,
  matches: (node: T) => boolean
): BoundedMatch<T> {
  let count = 0
  let match: T | undefined
  let top: T | undefined
  const visit = (node: T, currentTop: T): void => {
    if (matches(node)) {
      if (count === 0) {
        match = node
        top = currentTop
      }
      count++
      return
    }
    if (shape.isInstance(node)) return
    for (const child of shape.childrenOf(node)) visit(child, currentTop)
  }
  for (const root of roots) visit(root, root)
  return count === 1 ? { count, match, top } : { count }
}

/** Every node below and including `root`, parents before children, in child order. */
export function* descendants<T>(root: T, childrenOf: (node: T) => readonly T[]): Generator<T> {
  const pending: T[] = [root]
  while (pending.length > 0) {
    const node = pending.pop()
    if (node === undefined) break
    yield node
    const children = childrenOf(node)
    for (let index = children.length - 1; index >= 0; index--) {
      const child = children[index]
      if (child !== undefined) pending.push(child)
    }
  }
}
