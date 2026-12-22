import type { SceneGraph } from '../graph'
import { bindingOverrideField, hasInstanceOverride } from '../instances/overrides'
import { type InstanceScaleLevel, instanceScaleLevels } from '../scaling/levels'
import { isTextStyleLength } from '../scaling/node'
import { scaledAtFloat32 } from '../scaling/precision'
import type { SceneNode } from '../types'
import { effectBindingTarget } from './fields'

/**
 * The levels of the instances a binding of `field` takes, innermost first: that of the instance
 * that declares it, as an override of this layer, and of every instance outside it. A binding an
 * instance declares on a layer inside it is in that instance's component's units, which already
 * hold the scales of the instances nested inside, so those are not applied again. The outermost
 * declaration wins, as an outer override replaces an inner one; a binding no instance declares,
 * such as one the component gives, takes every instance's scale.
 */
function bindingScaleLevels(
  graph: SceneGraph,
  node: SceneNode,
  field: string,
  baseLevels?: readonly InstanceScaleLevel[]
): InstanceScaleLevel[] {
  const levels = baseLevels
    ? (baseLevels as InstanceScaleLevel[])
    : instanceScaleLevels(graph, node)
  if (levels.length === 0) return levels
  const override = bindingOverrideField(field)
  let declaring = -1
  for (let i = levels.length - 1; i >= 0; i--) {
    const { instance } = levels[i]
    if (
      instance !== null &&
      hasInstanceOverride(instance.instanceOverrides, instance.id, node.id, override)
    ) {
      declaring = i
      break
    }
  }
  return declaring <= 0 ? levels : levels.slice(declaring)
}

/** The scales of the instances a binding of `field` takes, innermost first. */
export function bindingScaleFactors(graph: SceneGraph, node: SceneNode, field: string): number[] {
  return bindingScaleLevels(graph, node, field).map((level) => level.factor)
}

/**
 * A number a variable gives a node's `field`, in the node's units: `scale` is the binding's
 * `variableBindingScales` entry. Figma scales a bound length as it scales the length unbound, in
 * float32 one instance at a time, innermost first. A field's entry holds its own unit, such as an
 * expression's multiplier, times the scales of the instances it takes. An effect's holds its unit
 * alone and takes every instance's scale, since a file saves the scale of the instances an
 * override skips into the effect's own multiplier, which reading it divides out. The unit is
 * applied first, then each instance's scale. Rotation takes its unit alone.
 */
export function scaledThroughLevels(length: number, levels: readonly InstanceScaleLevel[]): number {
  let result = length
  for (const level of levels) result = scaledAtFloat32(result, level.factor)
  return result
}

export function boundNumberAtScale(
  graph: SceneGraph,
  node: SceneNode,
  field: string,
  value: number,
  scale: number | undefined,
  baseLevels?: readonly InstanceScaleLevel[]
): number {
  const effect = effectBindingTarget(field) !== null
  if (field === 'rotation' || (scale === undefined && !effect)) {
    return scaledAtFloat32(value, scale ?? 1)
  }
  if (effect) {
    return scaledThroughLevels(
      scaledAtFloat32(value, scale ?? 1),
      baseLevels ?? instanceScaleLevels(graph, node)
    )
  }
  const levels = bindingScaleLevels(graph, node, field, baseLevels)
  const unit = Math.fround((scale ?? 1) / (levels.at(0)?.outward ?? 1))
  return scaledThroughLevels(scaledAtFloat32(value, unit), levels)
}

/**
 * A number a node's binding of `field` gives it, in the node's units. One its text style binds
 * (`styleBound`) is in the layer's own space, so its lengths take every instance's scale; the
 * layer's own bindings keep the units they recorded, and opacity is a fraction of a percentage.
 */
export function layerBoundNumber(
  graph: SceneGraph,
  node: SceneNode,
  field: string,
  value: number,
  styleBound: boolean,
  baseLevels?: readonly InstanceScaleLevel[]
): number {
  if (styleBound) {
    return isTextStyleLength(field)
      ? scaledThroughLevels(value, baseLevels ?? instanceScaleLevels(graph, node))
      : value
  }
  const scale = node.variableBindingScales[field]
  if (field === 'opacity') {
    return value * (scale ?? 1)
  }
  return boundNumberAtScale(graph, node, field, value, scale, baseLevels)
}
