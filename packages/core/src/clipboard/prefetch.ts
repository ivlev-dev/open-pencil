/**
 * Starts loading the `.fig` Kiwi codec so the first file open or clipboard read does not wait
 * for its schema. Loaded on demand so importing the editor does not pull the codec.
 */
export async function prefetchFigmaSchema(): Promise<void> {
  const { initCodec } = await import('@open-pencil/kiwi/fig/codec')
  await initCodec()
}
