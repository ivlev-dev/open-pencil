import { renderNodesToImageAsync } from '@open-pencil/core/io/formats/raster'

import type { NodePresentation } from '@/app/ai/attachment/presentation/types'
import type { ReferencedNode } from '@/app/ai/chat/context'
import type { EditorStore } from '@/app/editor/active-store'

export async function snapshotNode(
  store: EditorStore,
  messageId: string,
  node: ReferencedNode
): Promise<NodePresentation | null> {
  const renderer = store.renderer
  const liveNode = store.graph.getNode(node.id)
  if (!renderer || !liveNode) return null
  const maxDimension = Math.max(liveNode.width, liveNode.height, 1)
  const data = await renderNodesToImageAsync(
    renderer.ck,
    renderer,
    store.graph,
    store.state.currentPageId,
    [node.id],
    { scale: 320 / maxDimension, format: 'PNG' }
  )
  if (!data) return null
  const previewBytes = new Uint8Array(data.byteLength)
  previewBytes.set(data)
  return {
    id: crypto.randomUUID(),
    messageId,
    kind: 'node',
    name: node.name || node.type,
    preview: new Blob([previewBytes.buffer], { type: 'image/png' }),
    nodeId: node.id,
    nodeType: node.type,
    originalSize: { x: liveNode.width, y: liveNode.height }
  }
}

/** Previews of the layers a message mentions, leaving out any that cannot be drawn. */
export async function snapshotNodes(
  store: EditorStore,
  messageId: string,
  nodes: readonly ReferencedNode[]
): Promise<NodePresentation[]> {
  const attachments = await Promise.all(nodes.map((node) => snapshotNode(store, messageId, node)))
  return attachments.filter((attachment): attachment is NodePresentation => attachment !== null)
}
