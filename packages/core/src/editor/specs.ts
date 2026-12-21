import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import type { Vector } from '@open-pencil/scene-graph/primitives'
import { isDesignSystemSpec, withDesignSystem } from '@open-pencil/scene-graph/specs'

import { layerEditRefusal } from '#core/editor/read-only'
import type { EditorContext } from '#core/editor/types'
import { pushCreatedSubtreesUndo } from '#core/editor/undo'
import { resolveEditorProfile } from '#core/editor/views/profile'

import { recordEditAsync } from './history/edit'

/** The heading a new spec starts with, selected so typing replaces it. */
const NEW_SPEC_TITLE = 'Untitled'

/** Spec commands: placing a new spec and replacing its Markdown. */
/** How a spec placed from Markdown is named and kept. */
export interface PlacedSpec {
  name?: string
  /** A DESIGN.md: its front matter and the document's variables and text styles kept in step. */
  designSystem?: boolean
}

export function createSpecActions(
  ctx: EditorContext,
  sync: { syncSpecTokens: (specId: string) => void }
) {
  /**
   * Places a spec with its top-left at `position`, in `parentId`'s coordinates, starting with
   * a heading, and selects it. Returns the spec and its heading, which a caller types into.
   */
  async function createSpec(
    parentId: string,
    position: Vector
  ): Promise<{ spec: SceneNode; title: SceneNode | null }> {
    const [{ createSpecNode }, { appendSpecBlock }] = await Promise.all([
      import('#core/specs/node'),
      import('#core/specs/layers')
    ])
    const previousSelection = new Set(ctx.state.selectedIds)
    const spec = createSpecNode(ctx.graph, parentId, {
      x: Math.round(position.x),
      y: Math.round(position.y)
    })
    const title = appendSpecBlock(ctx.graph, spec, {
      kind: 'heading',
      source: `# ${NEW_SPEC_TITLE}`,
      node: ['h1', {}, NEW_SPEC_TITLE]
    })
    ctx.runLayoutForNode(spec.id)
    pushCreatedSubtreesUndo(ctx, 'Create spec', [spec.id], previousSelection)
    ctx.setSelectedIds(new Set([spec.id]))
    ctx.requestRender()
    return { spec, title }
  }

  /**
   * Refuses an edit that resumed after the document became read-only or was replaced while it
   * waited for Comark; thrown inside the edit, it rolls back what it drew.
   */
  function assertStillEditable(graph: SceneGraph) {
    if (ctx.graph !== graph) throw new Error('The document is no longer open')
    const refused = layerEditRefusal(resolveEditorProfile(ctx.state))
    if (refused) throw refused
  }

  /**
   * Replaces the spec `id`'s Markdown and redraws its blocks, as one undo step; calls that share a
   * `coalesceKey`, as a source editor's while someone types, make one step together.
   */
  async function setSpecMarkdown(
    id: string,
    markdown: string,
    { coalesceKey }: { coalesceKey?: string } = {}
  ): Promise<void> {
    const graph = ctx.graph
    if (graph.getNode(id)?.type !== 'SPEC') return
    const [{ assertSpecMarkdownLength, queueSpecBlocks }, { parseSpecBlocks }] = await Promise.all([
      import('#core/specs/layers'),
      import('#core/specs/parse')
    ])
    // Comark reads the Markdown before the edit opens, so nothing the person does meanwhile
    // joins its step.
    assertSpecMarkdownLength(markdown)
    const blocks = await parseSpecBlocks(markdown)
    assertStillEditable(graph)
    await recordEditAsync(ctx, { label: 'Edit spec', coalesceKey }, async () => {
      await queueSpecBlocks(graph, id, blocks)
      assertStillEditable(graph)
      ctx.runLayoutForNode(id)
    })
    ctx.requestRender()
  }

  /**
   * Places a spec of `markdown` with its top-left at `position`, in `parentId`'s coordinates,
   * named `name`, as one undo step, and selects it: what dropping a Markdown file does.
   */
  async function placeSpecMarkdown(
    parentId: string,
    position: Vector,
    markdown: string,
    { name, designSystem = false }: PlacedSpec = {}
  ): Promise<SceneNode> {
    const [{ assertSpecMarkdownLength, queueSpecBlocks }, { parseSpecBlocks }, { createSpecNode }] =
      await Promise.all([
        import('#core/specs/layers'),
        import('#core/specs/parse'),
        import('#core/specs/node')
      ])
    // Comark reads the Markdown before the edit opens, so nothing the person does meanwhile
    // joins its step.
    const graph = ctx.graph
    assertSpecMarkdownLength(markdown)
    // A DESIGN.md spec keeps its tokens in its front matter.
    const designSpecMarkdown = designSystem
      ? (await import('#core/io/formats/design-md/live')).designSpecMarkdown
      : null
    const blocks = await parseSpecBlocks(
      designSpecMarkdown ? await designSpecMarkdown(graph, markdown, name ?? 'Design') : markdown
    )
    assertStillEditable(graph)
    const spec = await recordEditAsync(
      ctx,
      { label: 'Place spec', selection: 'restore' },
      async () => {
        // The frame it was placed in may have been deleted while Comark read the Markdown.
        if (!graph.getNode(parentId)) throw new Error('The layer the spec was placed in is gone')
        const created = createSpecNode(graph, parentId, {
          x: Math.round(position.x),
          y: Math.round(position.y),
          ...(name ? { name } : {})
        })
        if (designSystem)
          graph.updateNode(created.id, { pluginData: withDesignSystem(created, true) })
        await queueSpecBlocks(graph, created.id, blocks)
        assertStillEditable(graph)
        ctx.runLayoutForNode(created.id)
        ctx.setSelectedIds(new Set([created.id]))
        return created
      }
    )
    ctx.requestRender()
    return spec
  }

  /**
   * Makes the spec `id` a DESIGN.md, or a spec like any other, as one undo step. Made one, its
   * Markdown is kept as `designSpecMarkdown` keeps it; turned off, its front matter stays as it is
   * and no longer follows the tokens.
   */
  async function setSpecDesignSystem(id: string, on: boolean): Promise<void> {
    const graph = ctx.graph
    const spec = graph.getNode(id)
    if (spec?.type !== 'SPEC' || isDesignSystemSpec(spec) === on) return
    const [{ readSpecMarkdown, queueSpecBlocks }, { parseSpecBlocks }] = await Promise.all([
      import('#core/specs/layers'),
      import('#core/specs/parse')
    ])
    // Made a DESIGN.md, the spec keeps its tokens in its front matter, which follows the document.
    const markdown = await readSpecMarkdown(graph, spec)
    const designed = on
      ? await (
          await import('#core/io/formats/design-md/live')
        ).designSpecMarkdown(graph, markdown, spec.name)
      : markdown
    const blocks = designed === markdown ? null : await parseSpecBlocks(designed)
    assertStillEditable(graph)
    await recordEditAsync(
      ctx,
      { label: on ? 'Make DESIGN.md' : 'Stop DESIGN.md', selection: 'keep' },
      async () => {
        const current = graph.getNode(id)
        if (!current) return
        graph.updateNode(id, { pluginData: withDesignSystem(current, on) })
        if (blocks) await queueSpecBlocks(graph, id, blocks)
        assertStillEditable(graph)
        ctx.runLayoutForNode(id)
      }
    )
    if (on) sync.syncSpecTokens(id)
    ctx.requestRender()
  }

  return { createSpec, setSpecMarkdown, placeSpecMarkdown, setSpecDesignSystem }
}
