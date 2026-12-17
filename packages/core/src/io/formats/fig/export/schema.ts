import { figWriteSchema } from '@open-pencil/fig'
import { getCompiledSchema, getDeflatedSchemaBytes } from '@open-pencil/kiwi/fig/codec'
import { compileSchema } from '@open-pencil/kiwi/schema-runtime'
import type { SceneGraph } from '@open-pencil/scene-graph'

type ExportCompiledSchema = ReturnType<typeof getCompiledSchema>

const completedBySchema = new WeakMap<object, ExportCompiledSchema>()

function compiledSchemaOf(schema: Parameters<typeof compileSchema>[0]): ExportCompiledSchema {
  let compiled = completedBySchema.get(schema)
  if (!compiled) {
    compiled = compileSchema(schema) as ExportCompiledSchema
    completedBySchema.set(schema, compiled)
  }
  return compiled
}

/**
 * The schema a write encodes with and embeds. A document from a .fig file keeps that file's own:
 * Figma's has more types and fields than OpenPencil's, and the records it keeps read as they were
 * saved. When the file predates values OpenPencil writes, such as Figma Motion's keyframe records,
 * it takes them beside its own (`figWriteSchema`).
 */
export function exportSchema(graph: SceneGraph): {
  compiled: ExportCompiledSchema
  schemaDeflated: Uint8Array
} {
  if (graph.figSchemaDeflated) {
    const { schema, deflated } = figWriteSchema(graph.figSchemaDeflated)
    return { compiled: compiledSchemaOf(schema), schemaDeflated: deflated }
  }
  return { compiled: getCompiledSchema(), schemaDeflated: getDeflatedSchemaBytes() }
}
