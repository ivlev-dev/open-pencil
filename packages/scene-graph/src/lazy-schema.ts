import * as v from 'valibot'

/**
 * A schema built the first time a value is parsed through it. Opening a document loads the
 * schema modules of the data it may read, and building every schema up front costs more than
 * most opens use; each is built once, on first read.
 */
export function lazySchema<Input, Output>(
  build: () => v.GenericSchema<Input, Output>
): v.GenericSchema<Input, Output> {
  let schema: v.GenericSchema<Input, Output> | undefined
  return v.lazy(() => (schema ??= build()))
}
