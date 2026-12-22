/**
 * The parts of design JSX Core's spec blocks need, without loading the renderer, streaming
 * parser, authoring reference, or code emitters. Each entry wraps the owning export in a
 * declaration of its own, since a package exports a name from one entry only.
 */
import { Instance as createInstance } from './elements/functions'
import type { instanceElementProps as elementProps } from './export/components/instances'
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

/** Instance props for a spec's instance block; loads the exporter only when a spec has one. */
export async function instanceElementProps(
  ...args: Parameters<typeof elementProps>
): Promise<ReturnType<typeof elementProps>> {
  const { instanceElementProps: props } = await import('./export/components/instances')
  return props(...args)
}
