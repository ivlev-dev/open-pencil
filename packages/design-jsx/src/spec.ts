/**
 * The parts of design JSX Core's spec blocks need, without loading the renderer, streaming
 * parser, or authoring reference. Each entry wraps the owning export in a declaration of its own,
 * since a package exports a name from one entry only.
 */
import { Instance as createInstance } from './elements/functions'
import { instanceElementProps as elementProps } from './export/components/instances'
import {
  componentReferences as references,
  type ComponentReference
} from './export/components/references'

export function Instance(
  ...args: Parameters<typeof createInstance>
): ReturnType<typeof createInstance> {
  return createInstance(...args)
}

export function componentReferences(...args: Parameters<typeof references>): ComponentReference {
  return references(...args)
}

export function instanceElementProps(
  ...args: Parameters<typeof elementProps>
): ReturnType<typeof elementProps> {
  return elementProps(...args)
}
