import { deflateSync } from 'fflate'

import { figmaSchema } from '@open-pencil/kiwi/fig'
import { decodeFigSchema } from '@open-pencil/kiwi/fig/parse'
import { encodeBinarySchema, widenSchema, type Schema } from '@open-pencil/kiwi/schema-runtime'

interface WriteSchemaEntry {
  key: Uint8Array
  schema: Schema
  /** The widened schema's deflated bytes; null when the file schema lacked nothing. */
  deflated: Uint8Array | null
}

const MAX_CACHED_WRITE_SCHEMAS = 8
const writeSchemas: WriteSchemaEntry[] = []

function sameBytes(left: Uint8Array, right: Uint8Array): boolean {
  if (left === right) return true
  if (left.byteLength !== right.byteLength) return false
  for (let i = 0; i < left.byteLength; i++) if (left[i] !== right[i]) return false
  return true
}

/**
 * The schema a write into a `.fig` file encodes with and embeds, decoded and deflated. A file's
 * schema lacks what Figma had not shipped when it was saved and what only OpenPencil writes, such
 * as `StackJustify.SPACE_BETWEEN` in an older file or keyframe records before Figma Motion, so it
 * takes those from OpenPencil's (`widenSchema`). The writer cannot know which values an edit will
 * need before it encodes, so the file always takes all of them: a file from Figma gets OpenPencil's
 * additions on every save, and only a file that lacks nothing, such as one OpenPencil wrote, keeps
 * its bytes. Widened schemas are cached by content, since every save of a file embeds the same
 * schema.
 */
export function figWriteSchema(schemaDeflated: Uint8Array): {
  schema: Schema
  deflated: Uint8Array
} {
  const cached = writeSchemas.find((entry) => sameBytes(entry.key, schemaDeflated))
  if (cached) {
    return {
      schema: cached.schema,
      deflated: cached.deflated ?? schemaDeflated
    }
  }
  const file = decodeFigSchema(schemaDeflated)
  const widened = widenSchema(file, figmaSchema)
  const schema = widened ?? file
  const deflated = widened ? deflateSync(encodeBinarySchema(widened)) : null
  writeSchemas.push({ key: schemaDeflated.slice(), schema, deflated })
  if (writeSchemas.length > MAX_CACHED_WRITE_SCHEMAS) writeSchemas.shift()
  return { schema, deflated: deflated ?? schemaDeflated }
}
