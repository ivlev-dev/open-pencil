import * as v from 'valibot'

import { TEXT_BINDABLE_FIELDS, type TextBindableField } from '@open-pencil/scene-graph'

import { parseFigma } from '#core/figma-api/validation'

/** Figma's message for a text field it cannot bind. */
export function assertTextBindableField(method: string, field: unknown): TextBindableField {
  return parseFigma(v.picklist(TEXT_BINDABLE_FIELDS), field, method, 'field')
}
