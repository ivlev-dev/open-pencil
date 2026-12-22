/** Whether a tool answered with an error rather than throwing it. */
export function isToolError(result: unknown): result is { error: unknown } {
  return typeof result === 'object' && result !== null && 'error' in result
}
