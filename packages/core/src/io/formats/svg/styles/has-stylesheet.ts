import type { Element } from '@xmldom/xmldom'

import { parseSVGDocument } from '#core/io/formats/svg/document'

export function isStylesheet(element: Element): boolean {
  return element.localName === 'style'
}

/** The `<style>` elements of an SVG, in document order. */
export function stylesheets(root: Element): Element[] {
  return Array.from(root.getElementsByTagName('*')).filter(isStylesheet)
}

/** Whether SVG markup holds a `<style>` element, whose rules only a CSS engine applies. */
export function hasStylesheet(markup: string): boolean {
  const root = parseSVGDocument(markup)?.documentElement
  return root ? stylesheets(root).length > 0 : false
}
