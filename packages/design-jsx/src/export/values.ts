/** Plain values in a JSX prop, kept apart from emission so references need no emitter. */
/** A paint, effect, or variable helper call inside a prop value, such as `solid("#FF0000")`. */
export class HelperCall {
  constructor(
    readonly helper: string,
    readonly args: JSXValue[]
  ) {}
}

/**
 * A name the export declares before the JSX, such as the `card1` of `ref={card1}`, or one of its
 * members, such as the `theme.Page` of a variable `defineVars` declared.
 */
export class Reference {
  constructor(
    readonly name: string,
    readonly member?: string
  ) {}
}

/** A prop value: plain data, possibly holding helper calls. Undefined object fields are left out. */
export type JSXValue =
  | string
  | number
  | boolean
  | null
  | HelperCall
  | Reference
  | JSXValue[]
  | { [key: string]: JSXValue | undefined }

/** A prop name and its value. */
export type JSXProp = [name: string, value: JSXValue]
