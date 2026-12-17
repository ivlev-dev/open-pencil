import { tryOnScopeDispose, watchImmediate } from '@vueuse/core'
import { computed, shallowReactive, shallowRef, watch } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import type { Editor } from '@open-pencil/core'
import type { SceneNode } from '@open-pencil/scene-graph'

import { useEditor } from '#vue/editor/context'
import { useRetainedActivity } from '#vue/lifecycle/retention/context'

export interface SelectedNodeState {
  nodes: ComputedRef<SceneNode[]>
  node: ComputedRef<SceneNode | null>
  dispose: () => void
}

/**
 * A detached copy of a value a projection holds: arrays and plain objects everywhere, other
 * built-ins as `structuredClone` copies them. Primitives pass through.
 */
function cloneValue<T>(value: T): T {
  if (Array.isArray(value)) {
    const copy: unknown[] = []
    for (const item of value) copy.push(cloneValue(item))
    return copy as T
  }
  if (value !== null && typeof value === 'object') {
    const prototype = Object.getPrototypeOf(value)
    if (prototype === Object.prototype || prototype === null) {
      const copy: Record<string, unknown> = {}
      for (const key of Object.keys(value)) {
        Reflect.set(copy, key, cloneValue(Reflect.get(value, key)))
      }
      return copy as T
    }
    return structuredClone(value)
  }
  return value
}

/**
 * A shallow node copy whose nested values detach on first read: the panel usually reads only a
 * few fields, so making a projection does not clone every array the graph holds. Writes mark
 * their value detached so reads return the same object until the next update replaces it.
 */
function detachNode(node: SceneNode): SceneNode {
  const target = { ...node }
  const detached = new Set<PropertyKey>()
  return new Proxy(target, {
    get(current, key) {
      const value: unknown = Reflect.get(current, key)
      if (
        typeof key !== 'string' ||
        value === null ||
        typeof value !== 'object' ||
        detached.has(key)
      ) {
        return value
      }
      const copy = cloneValue(value)
      Reflect.set(current, key, copy)
      detached.add(key)
      return copy
    },
    set(current, key, value) {
      const written = Reflect.set(current, key, value)
      if (typeof key === 'string' && value !== null && typeof value === 'object') {
        detached.add(key)
      } else {
        detached.delete(key)
      }
      return written
    }
  })
}

/**
 * The selected layers as the panel shows them: text has the style of its first character, or of
 * its selected characters while it is edited, which the panel then edits.
 */
export function selectedNodesAsShown(editor: Editor): SceneNode[] {
  if (editor.state.editingTextId) void editor.state.textSelectionVersion
  return editor.getSelectedNodes().map((node) => {
    const style = editor.getTextSelectionStyle(node)
    return style ? { ...node, ...style } : node
  })
}

/** Selected-node copies with property-level preview tracking; never proxies the graph. */
export function createSelectedNodeState(
  editor: Editor,
  active?: Readonly<Ref<boolean>>
): SelectedNodeState {
  const selected = shallowRef<SceneNode[]>([])
  const nodes = computed<SceneNode[]>(() => selected.value)
  const node = computed(() => (nodes.value.length === 1 ? nodes.value[0] : null))
  let byId = new Map<string, SceneNode>()

  function rebuild() {
    const next = selectedNodesAsShown(editor).map((source) => shallowReactive(detachNode(source)))
    byId = new Map(next.map((projected) => [projected.id, projected]))
    selected.value = next
  }

  function refresh() {
    rebuild()
  }

  /** Moves only the changed properties of a selected layer, keeping its projection identity. */
  function refreshSelectedNode(id: string, changes: Partial<SceneNode>) {
    if (!editor.state.selectedIds.has(id)) return
    if (editor.state.editingTextId === id) {
      rebuild()
      return
    }
    const projected = byId.get(id)
    const source = editor.graph.getNode(id)
    if (!projected || !source) {
      rebuild()
      return
    }
    for (const key of Object.keys(changes) as (keyof SceneNode)[]) {
      const value = source[key]
      if (value !== null && typeof value === 'object') {
        Reflect.set(projected, key, cloneValue(value))
      } else if (!Object.is(projected[key], value)) {
        Reflect.set(projected, key, value)
      }
    }
  }

  function updatePreview(id: string, changes: Partial<SceneNode>) {
    if (!editor.state.selectedIds.has(id)) return
    const projected = byId.get(id)
    if (!projected) return
    for (const key of Object.keys(changes) as (keyof SceneNode)[]) {
      const value = changes[key]
      if (value === undefined) continue
      if (value !== null && typeof value === 'object') {
        // Reflect.set goes through the shallow reactive proxy's own setter, so only the changed
        // properties' consumers update and the graph stays untouched.
        Reflect.set(projected, key, cloneValue(value))
      } else if (!Object.is(projected[key], value)) {
        Reflect.set(projected, key, value)
      }
    }
  }

  const dispose = watchImmediate(
    () => active?.value ?? true,
    (enabled, _previous, onCleanup) => {
      if (!enabled) return
      rebuild()
      onCleanup(
        watch(
          [() => editor.state.editingTextId, () => editor.state.textSelectionVersion],
          rebuild,
          { flush: 'sync' }
        )
      )
      onCleanup(editor.onEditorEvent('node:previewUpdated', updatePreview))
      onCleanup(
        editor.onEditorEvent('node:updated', (id, changes) => {
          refreshSelectedNode(id, changes)
        })
      )
      onCleanup(editor.onEditorEvent('selection:changed', refresh))
      onCleanup(editor.onEditorEvent('graph:replaced', refresh))
      onCleanup(editor.onEditorEvent('page:changed', refresh))
      onCleanup(
        editor.onEditorEvent('node:created', (created) => {
          if (created.parentId && editor.state.selectedIds.has(created.parentId)) refresh()
        })
      )
      onCleanup(
        editor.onEditorEvent('node:deleted', (id, parentId) => {
          if (
            editor.state.selectedIds.has(id) ||
            (parentId && editor.state.selectedIds.has(parentId))
          )
            refresh()
        })
      )
      onCleanup(
        editor.onEditorEvent('node:reparented', (id, oldParentId, newParentId) => {
          if (
            editor.state.selectedIds.has(id) ||
            (oldParentId && editor.state.selectedIds.has(oldParentId)) ||
            editor.state.selectedIds.has(newParentId)
          )
            refresh()
        })
      )
      onCleanup(
        editor.onEditorEvent('node:reordered', (_id, parentId, _index, previousParentId) => {
          if (
            editor.state.selectedIds.has(parentId) ||
            (previousParentId && editor.state.selectedIds.has(previousParentId))
          )
            refresh()
        })
      )
    },
    { flush: 'sync' }
  )
  return { nodes, node, dispose }
}

export function useSelectedNodeState(editor = useEditor()): SelectedNodeState {
  const state = createSelectedNodeState(editor, useRetainedActivity())
  tryOnScopeDispose(state.dispose)
  return state
}
