import { isEqual } from 'es-toolkit'

import type { SceneGraph, SceneNode } from '@open-pencil/scene-graph'
import { readSpecBlock } from '@open-pencil/scene-graph/specs'

import type { EditorContext } from '#core/editor/types'
import type { TokenImportPlan } from '#core/io/formats/design-tokens/plan'
import { specBlockOf } from '#core/specs/prose'

/** How the editor imports tokens: as one undo step, as the Variables window's import does. */
export interface SpecTokenImport {
  importDesignTokens: (plan: TokenImportPlan) => unknown
}

/** Whether a change to `node` can change what a spec's DESIGN.md front matter holds or shows. */
function touchesFrontmatter(node: SceneNode): boolean {
  const block = readSpecBlock(node)
  return block?.kind === 'raw' && block.source.startsWith('---')
}

/** The text fields a prose or code block's Markdown is written from. */
const TEXT_FIELDS: ReadonlySet<string> = new Set(['text', 'styleRuns', 'textParagraphs'])

/** Whether `changes` to a layer in a block can change the Markdown the block writes. */
function changesMarkdown(block: SceneNode, changes: object): boolean {
  const fields = Object.keys(changes)
  // An instance's Markdown is written from all it sets; the record itself is plugin data.
  if (readSpecBlock(block)?.kind === 'instance')
    return fields.some((field) => field !== 'pluginData')
  return fields.some((field) => TEXT_FIELDS.has(field))
}

/**
 * Keeps the Markdown each spec block records in step with what it shows, for readers that cannot
 * wait for Comark, such as design JSX export and the clipboard. Whenever a block's text, or an
 * instance block's variant, properties, or overrides, change, by editing, undo and redo, a
 * script, or a collaborator, Comark writes the block's Markdown again and the block records it. The record is derived from the text, so it is written outside every edit
 * and takes no undo step of its own: undo restores a text with the Markdown it had.
 */
export function createSpecMarkdownRecorder(ctx: EditorContext) {
  const pending = new Set<string>()
  /** Blocks a collaborator's change reached, drawn again from their merged Markdown. */
  const merged = new Set<string>()
  /** Blocks whose typing Comark is still writing, by how many passes are writing it. */
  const recording = new Map<string, number>()
  /** Blocks a collaborator's change reached while their own typing was still being recorded. */
  const waiting = new Set<string>()
  /**
   * The Markdown each block's unrecorded typing started from, which a collaborator's change that
   * arrives before it is recorded is merged against.
   */
  const bases = new Map<string, string>()

  async function record(layerId: string) {
    const graph = ctx.graph
    const layer = graph.getNode(layerId)
    if (!layer) return
    recording.set(layerId, (recording.get(layerId) ?? 0) + 1)
    try {
      const { blockLayerMarkdown, recordBlockMarkdown, specBlockState } =
        await import('#core/specs/layers')
      const shown = await specBlockState(graph, layer)
      const base = bases.get(layerId) ?? readSpecBlock(layer)?.source ?? ''
      const typed = await blockLayerMarkdown(graph, layer)
      const current = graph.getNode(layerId)
      // A block changed again meanwhile was scheduled again, and that pass records it.
      if (ctx.graph !== graph || !current || !isEqual(await specBlockState(graph, current), shown))
        return
      // A collaborator's typing that arrived meanwhile stays: the typing here is made again on it,
      // and the block draws both once this pass ends.
      const arrived = readSpecBlock(current)?.source ?? base
      const { rebaseEdit } = await import('#core/specs/merge')
      const source = rebaseEdit(base, typed, arrived)
      graph.runOutsideEdits(() => recordBlockMarkdown(graph, current, source))
      bases.delete(layerId)
      if (source !== typed) waiting.add(layerId)
    } finally {
      const left = (recording.get(layerId) ?? 1) - 1
      if (left > 0) recording.set(layerId, left)
      else recording.delete(layerId)
      if (left === 0 && waiting.delete(layerId)) schedule(merged, layerId)
    }
  }

  /** Whether typing in the block is still to be recorded, which a redraw would draw over. */
  function typing(layerId: string): boolean {
    return pending.has(layerId) || recording.has(layerId)
  }

  /**
   * A collaborator's change brings the block's Markdown, merged character by character with this
   * peer's, so the block is drawn from it rather than recording its text over it. Typing here
   * that is not recorded yet is recorded first, and the block is drawn after it.
   */
  async function redraw(layerId: string) {
    const graph = ctx.graph
    const layer = graph.getNode(layerId)
    if (!layer) return
    if (typing(layerId)) {
      waiting.add(layerId)
      return
    }
    const { redrawSpecBlock, specBlockState } = await import('#core/specs/layers')
    const shown = await specBlockState(graph, layer)
    const changed = await redrawSpecBlock(graph, layer, async (draw) => {
      const current = graph.getNode(layerId)
      if (typing(layerId) || !current || !isEqual(await specBlockState(graph, current), shown)) {
        waiting.add(layerId)
        return
      }
      graph.runOutsideEdits(draw)
    })
    if (!changed || ctx.graph !== graph) return
    if (layer.parentId) ctx.runLayoutForNode(layer.parentId)
    ctx.requestRender()
  }

  function flush() {
    const ids = [...pending]
    const fromPeers = [...merged]
    pending.clear()
    merged.clear()
    for (const id of ids) void record(id)
    for (const id of fromPeers) void redraw(id)
  }

  function schedule(into: Set<string>, layerId: string) {
    if (pending.size === 0 && merged.size === 0) queueMicrotask(flush)
    into.add(layerId)
  }

  ctx.onEditorEvent('node:updated', (id, changes) => {
    const node = ctx.graph.getNode(id)
    const found = node && specBlockOf(ctx.graph, node)
    if (!found) return
    const peer = ctx.graph.isApplyingPeerChanges
    if (!peer && !changesMarkdown(found.layer, changes)) return
    // Typing starts from the Markdown the block records now, before any collaborator changes it.
    if (!peer && !bases.has(found.layer.id))
      bases.set(found.layer.id, readSpecBlock(found.layer)?.source ?? '')
    schedule(peer ? merged : pending, found.layer.id)
  })
}

/**
 * Keeps the tokens specs show in step with their variables: a variable, collection, or text style
 * changing, by editing, undo, a script, or a collaborator, draws the tokens again once the burst of
 * changes settles, and writes them into a DESIGN.md front matter. The values are derived, so they
 * are drawn outside every edit and take no undo step; the text being typed into is left alone until
 * the next change. Tokens typed into a DESIGN.md front matter go the other way: they are imported
 * into the variables and text styles as an undo step of their own.
 */
export function createSpecTokenSync(ctx: EditorContext, tokens: SpecTokenImport) {
  /** The graph a redraw is queued for, so a replaced document's queued pass never blocks the next. */
  let scheduled: SceneGraph | null = null
  /** Specs whose front matter changed, whose tokens are imported before the redraw. */
  const edited = new Set<string>()
  /** Specs whose front matter was being typed into, imported once the typing ends. */
  const typing = new Set<string>()
  /**
   * The Markdown this sync last wrote into each front matter block. A block that still holds it
   * shows the document's tokens, never ones typed into it: importing it back could bring back a
   * value an undo has since taken away.
   */
  const written = new Map<string, string>()
  /**
   * Each front matter block as the sync last had it in step with the document, written or
   * imported: an import takes only the tokens changed since, so one left alone never brings back
   * a value a collaborator or a script has changed meanwhile.
   */
  const synced = new Map<string, string>()

  /** Imports the tokens typed into the edited specs' front matter. */
  async function importEdited(graph: SceneGraph) {
    const specIds = [...edited]
    edited.clear()
    if (specIds.length === 0) return
    const { designFrontmatterImport, specDesignFrontmatter } =
      await import('#core/io/formats/design-md/live')
    for (const id of specIds) {
      const spec = graph.getNode(id)
      const front = spec?.type === 'SPEC' ? specDesignFrontmatter(graph, spec) : null
      if (!front) continue
      if (written.get(front.layer.id) === front.source) continue
      if (front.layer.id === ctx.state.editingTextId) {
        typing.add(id)
        continue
      }
      // A block typed into holds the person's Markdown now, not the sync's: forgetting the
      // sync's write lets that Markdown typed again later read as the edit it is.
      written.delete(front.layer.id)
      const plan = await designFrontmatterImport(graph, front.source, synced.get(front.layer.id))
      synced.set(front.layer.id, front.source)
      if (plan && ctx.graph === graph) await tokens.importDesignTokens(plan)
    }
  }

  async function redraw(graph: SceneGraph) {
    if (scheduled === graph) scheduled = null
    if (ctx.graph !== graph) return
    if (edited.size > 0) await importEdited(graph)
    if (ctx.graph !== graph) return
    const specs = [...graph.getAllNodes()].filter((node) => node.type === 'SPEC')
    if (specs.length === 0) return
    const editing = ctx.state.editingTextId
    const { redrawSpecTokens } = await import('#core/specs/tokens/redraw')
    const changed = await redrawSpecTokens(graph, specs, {
      skip: new Set(editing ? [editing] : []),
      write: (draw) => graph.runOutsideEdits(draw),
      wrote: (layerId, source) => {
        written.set(layerId, source)
        synced.set(layerId, source)
      }
    })
    if (ctx.graph !== graph || changed.length === 0) return
    graph.runOutsideEdits(() => {
      for (const spec of changed) ctx.runLayoutForNode(spec.id)
    })
    ctx.requestRender()
  }

  function schedule(graph: SceneGraph) {
    if (scheduled === graph) return
    scheduled = graph
    // The record changes right after it reports, so the values are read once it has.
    setTimeout(() => void redraw(graph), 0)
  }

  function observe(graph: SceneGraph) {
    return graph.observeNodeChanges({
      before: (node) => {
        if (node.sharedStyleType === 'TEXT') schedule(graph)
        else if (touchesFrontmatter(node) && node.parentId) {
          edited.add(node.parentId)
          schedule(graph)
        }
      },
      created: (node) => {
        if (!touchesFrontmatter(node) || !node.parentId) return
        edited.add(node.parentId)
        schedule(graph)
      },
      beforeRecord: () => schedule(graph)
    })
  }

  let stop = observe(ctx.graph)
  ctx.onEditorEvent('graph:replaced', (graph) => {
    stop()
    edited.clear()
    typing.clear()
    written.clear()
    synced.clear()
    stop = observe(graph)
  })
  // Front matter left while it was typed into is imported once the typing ends, even when the
  // end itself records nothing, as after a formatting change recorded the typing already; and
  // the text left alone meanwhile is drawn with the tokens as they are now.
  ctx.onEditorEvent('text:edit-ended', () => {
    for (const id of typing) edited.add(id)
    typing.clear()
    schedule(ctx.graph)
  })

  return {
    /** Brings a spec just made a DESIGN.md in step: its front matter's tokens, then the document's. */
    syncSpecTokens(specId: string) {
      edited.add(specId)
      schedule(ctx.graph)
    }
  }
}
