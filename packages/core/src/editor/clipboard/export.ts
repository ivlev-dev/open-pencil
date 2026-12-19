import type { EditorContext } from '#core/editor/types'

export function createClipboardExportActions(ctx: EditorContext) {
  /** The characters of one selected text layer, as Figma copies them; anything else copies nothing. */
  function copySelectionAsText(ids: string[]): string | null {
    const node = ids.length === 1 ? ctx.graph.getNode(ids[0]) : undefined
    return node?.type === 'TEXT' ? node.text : null
  }

  async function copySelectionAsSVG(ids: string[]): Promise<string | null> {
    const nodeIds =
      ids.length > 0 ? ids : ctx.graph.getChildren(ctx.state.currentPageId).map((n) => n.id)
    const { renderNodesToLaidOutSVG } = await import('#core/io/formats/svg/text/layout')
    return renderNodesToLaidOutSVG(ctx.graph, ctx.state.currentPageId, nodeIds)
  }

  async function copySelectionAsJSX(ids: string[]): Promise<string | null> {
    if (ids.length === 0) return null
    const { selectionToJSX } = await import('@open-pencil/design-jsx')
    return selectionToJSX(ids, ctx.graph)
  }

  return { copySelectionAsText, copySelectionAsSVG, copySelectionAsJSX }
}
