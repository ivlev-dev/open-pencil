import { layerComponents, layerMarkup } from '@open-pencil/dom-css/export'
import { html } from '@open-pencil/emit'
import type { SceneGraph } from '@open-pencil/scene-graph'

import { vectorElement } from '#core/io/formats/html/vectors'
import { lottieFileSource } from '#core/io/formats/lottie/files'

import type { CodeFile, LayerCodeOptions } from './meta'

export { CODE_FRAMEWORKS, type CodeFile, type CodeFramework, type LayerCodeOptions } from './meta'

/**
 * Layers as the Code panel generates them: each a Vue or React component, as the Storybook export
 * generates a component set's, or all of them as one HTML page with its stylesheet in a `<style>`
 * before the markup and its scripts after. Images and animations the HTML points at follow it
 * as files under `assets/`. A layer marked as a Lottie animation plays it with the dotLottie
 * player in place of its layers.
 */
export async function layerCode(
  graph: SceneGraph,
  layerIds: readonly string[],
  { framework, styling }: LayerCodeOptions
): Promise<CodeFile[]> {
  const lottieFile = await lottieFileSource(graph, layerIds)
  if (framework === 'html') {
    const {
      html: markup,
      css,
      layerIds: drawn,
      images,
      scripts
    } = await layerMarkup(graph, layerIds, { vectorElement, lottieFile, styling })
    // The stylesheet's own element comes first and the scripts last, and they draw no layer.
    const parts = [
      ...(css ? [html.styleElement(`\n${css}\n`)] : []),
      markup,
      ...scripts.map((script) => `<script>${script}</script>`)
    ]
    const page: CodeFile = {
      path: 'index.html',
      content: parts.join('\n\n'),
      layerIds: [...(css ? [null] : []), ...drawn, ...scripts.map(() => null)]
    }
    return [page, ...images]
  }
  const components = await layerComponents(graph, layerIds, framework, {
    vectorElement,
    lottieFile,
    styling
  })
  return components.flatMap((component) => component.files)
}
