/** The tools whose streamed input the canvas previews before they run. */
export const PREVIEW_TOOLS = ['render', 'create_spec', 'set_spec'] as const
export type PreviewTool = (typeof PREVIEW_TOOLS)[number]
