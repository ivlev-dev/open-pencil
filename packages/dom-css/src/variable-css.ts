/** The CSS-side token helpers Core reads without the DOM/CSS export bundle. */
import { cssFormulaSource as formulaSource } from './tokens/formula'
import { variableCSSNames as cssNames } from './tokens/names'
import { variableUnit as unit } from './tokens/values'

export function cssFormulaSource(
  ...args: Parameters<typeof formulaSource>
): ReturnType<typeof formulaSource> {
  return formulaSource(...args)
}

export function variableCSSNames(
  ...args: Parameters<typeof cssNames>
): ReturnType<typeof cssNames> {
  return cssNames(...args)
}

export function variableUnit(...args: Parameters<typeof unit>): ReturnType<typeof unit> {
  return unit(...args)
}
