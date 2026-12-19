import type { createFigDocumentSession, figCheckpointRecords } from '@open-pencil/fig'

/** The `.fig` session constructors the reader uses once the format's runtime is loaded. */
export interface FigReaderRuntime {
  createFigDocumentSession: typeof createFigDocumentSession
  figCheckpointRecords: typeof figCheckpointRecords
}

let runtime: FigReaderRuntime | null = null

/** Registers the format runtime when the `.fig` reader module loads it. */
export function setFigReaderRuntime(next: FigReaderRuntime): void {
  runtime = next
}

/** The `.fig` runtime, or an error when a formula needs it before the format is loaded. */
export function figReaderRuntime(): FigReaderRuntime {
  if (!runtime) throw new Error('The .fig reader runtime has not been loaded')
  return runtime
}
