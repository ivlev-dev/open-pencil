import type { SceneNode } from '@open-pencil/scene-graph'

import { newLayerDefaults } from '#core/editor/shapes/defaults'

import { createComponentAuthoringActions } from './components/authoring'
import { createBehaviourActions } from './components/behaviours'
import { createComponentInstanceActions } from './components/instances'
import { createComponentPropertyActions } from './components/properties'
import { createSlotActions } from './components/slots'
import { createSlotAuthoringActions } from './components/slots/authoring'
import { createVariantActions } from './components/variants'
import { applyVariantProperties, variantSetProps } from './components/variants/set'
import { recordEdit } from './history/edit'
import type { EditorContext } from './types'

/**
 * Whether making a component from this layer turns the layer itself into the component. Figma
 * converts a frame or a group in place, from the canvas and from the plugin API, and wraps any
 * other layer.
 */
export function becomesComponent(node: SceneNode): boolean {
  return node.type === 'FRAME' || node.type === 'GROUP'
}

/** Look of a component wrapped around layers: white like a new component, named after one layer. */
export function componentWrapProps(nodes: readonly SceneNode[]): Partial<SceneNode> {
  return {
    ...newLayerDefaults('COMPONENT'),
    ...(nodes.length === 1 ? { name: nodes[0].name } : {})
  }
}

export function createComponentActions(ctx: EditorContext) {
  function createComponentFromSelection(
    selectedNodes: SceneNode[],
    wrapSelectionInContainer: (
      type: 'GROUP' | 'FRAME' | 'COMPONENT' | 'COMPONENT_SET',
      nodes: SceneNode[],
      extra?: Partial<SceneNode>
    ) => string | null
  ) {
    if (selectedNodes.length === 0) return

    if (selectedNodes.length === 1) {
      const node = selectedNodes[0]

      if (node.type === 'COMPONENT') return

      if (becomesComponent(node)) {
        recordEdit(ctx, { label: 'Create component', selection: 'restore' }, () => {
          ctx.graph.updateNode(node.id, { type: 'COMPONENT' })
          ctx.setSelectedIds(new Set([node.id]))
        })
        return
      }
    }

    wrapSelectionInContainer('COMPONENT', selectedNodes, componentWrapProps(selectedNodes))
  }

  function createComponentSetFromComponents(
    selectedNodes: SceneNode[],
    wrapSelectionInContainer: (
      type: 'GROUP' | 'FRAME' | 'COMPONENT' | 'COMPONENT_SET',
      nodes: SceneNode[],
      extra?: Partial<SceneNode>
    ) => string | null
  ) {
    if (selectedNodes.length < 2) return
    if (!selectedNodes.every((n) => n.type === 'COMPONENT')) return
    const parentId = selectedNodes[0].parentId ?? ctx.state.currentPageId
    const containerId = wrapSelectionInContainer(
      'COMPONENT_SET',
      selectedNodes,
      variantSetProps(ctx.graph, selectedNodes, parentId, 'canvas')
    )
    if (!containerId) return
    applyVariantProperties(ctx.graph, selectedNodes, containerId)
  }

  const instanceActions = createComponentInstanceActions(ctx)
  const variantActions = createVariantActions(ctx)
  const componentPropertyActions = createComponentPropertyActions(
    ctx,
    variantActions.switchInstanceVariant
  )

  return {
    createComponentFromSelection,
    createComponentSetFromComponents,
    ...instanceActions,
    focusComponent: (componentId: string, switchPage: (pageId: string) => Promise<void>) =>
      import('./components/focus').then(({ createComponentFocusActions }) =>
        createComponentFocusActions(ctx).focusComponent(componentId, switchPage)
      ),
    goToMainComponent: (
      selectedNode: SceneNode | undefined,
      switchPage: (pageId: string) => Promise<void>
    ) =>
      import('./components/focus').then(({ createComponentFocusActions }) =>
        createComponentFocusActions(ctx).goToMainComponent(selectedNode, switchPage)
      ),
    ...variantActions,
    ...componentPropertyActions,
    ...createSlotActions(ctx),
    ...createComponentAuthoringActions(ctx),
    ...createSlotAuthoringActions(ctx),
    ...createBehaviourActions(ctx, variantActions)
  }
}
