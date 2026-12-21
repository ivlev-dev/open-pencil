import type { SceneGraph } from '@open-pencil/scene-graph'

const originalFigArchives = new WeakMap<SceneGraph, () => Promise<Uint8Array>>()

export function registerOriginalFigArchive(
  graph: SceneGraph,
  requestArchive: () => Promise<Uint8Array>
): void {
  originalFigArchives.set(graph, requestArchive)
}

export async function originalFigArchive(graph: SceneGraph): Promise<Uint8Array | null> {
  const local = await originalFigArchives.get(graph)?.()
  if (local) return local
  const { requestOriginalArchive } = await import('#core/kiwi/fig/population/client')
  return requestOriginalArchive(graph)
}

export function releaseOriginalFigArchive(graph: SceneGraph): void {
  originalFigArchives.delete(graph)
}
