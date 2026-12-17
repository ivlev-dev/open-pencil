import { parseSchema, type Schema } from '../schema-runtime'
import schemaText from './schema/fig.kiwi?raw'

let parsed: Schema | null = null

/** OpenPencil's Kiwi schema, parsed on first use and kept for every later lookup. */
export function getFigmaSchema(): Schema {
  return (parsed ??= parseSchema(schemaText))
}

/**
 * The schema as a lazy view: reading its `package` or `definitions` parses `fig.kiwi` once. It
 * is a plain object with getters, so spreading and `structuredClone` read the real schema.
 */
const lazySchema: Schema = {
  get package() {
    return getFigmaSchema().package
  },
  get definitions() {
    return getFigmaSchema().definitions
  }
}

export { lazySchema as figmaSchema }
export default lazySchema
