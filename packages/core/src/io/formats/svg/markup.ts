/** Whether text is an SVG document, such as markup copied from a code editor or Figma's Copy as SVG. */
export function isSVGMarkup(text: string): boolean {
  return /^\s*(?:<\?xml[^>]*>\s*)?(?:<!--[\s\S]*?-->\s*)*(?:<!DOCTYPE[^>]*>\s*)?<svg[\s>]/i.test(
    text
  )
}
