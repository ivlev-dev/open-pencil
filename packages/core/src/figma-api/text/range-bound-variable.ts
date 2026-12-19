import type { SceneNode, TextBindableField } from '@open-pencil/scene-graph'

import { variableAlias, type FigmaVariableAlias } from '#core/figma-api/variables/values'

import { getStyledTextSegments } from './style'

/** The variable `field` of every character of the range is bound to, `null`, or `mixed`. */
export function getRangeBoundVariable(
  node: SceneNode,
  start: number,
  end: number,
  field: TextBindableField,
  mixed: symbol
): FigmaVariableAlias | null | symbol {
  const segments = getStyledTextSegments(node, ['boundVariables'], start, end)
  const ids = new Set(
    segments.map(
      (segment) =>
        (segment.boundVariables as Partial<Record<string, FigmaVariableAlias>> | undefined)?.[field]
          ?.id ?? null
    )
  )
  if (ids.size > 1) return mixed
  const [id] = ids
  return id ? variableAlias(id) : null
}
