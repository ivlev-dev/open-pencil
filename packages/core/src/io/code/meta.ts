import type { ComponentStyling } from '@open-pencil/dom-css/export'

/** What layers can be generated as: Vue or React components, or HTML. */
export const CODE_FRAMEWORKS = ['vue', 'react', 'html'] as const
export type CodeFramework = (typeof CODE_FRAMEWORKS)[number]

/** A generated file, and for markup the layer each of its elements draws, `null` for none. */
export interface CodeFile {
  path: string
  content: string | Uint8Array
  layerIds?: (string | null)[]
}

export interface LayerCodeOptions {
  framework: CodeFramework
  styling: ComponentStyling
}
