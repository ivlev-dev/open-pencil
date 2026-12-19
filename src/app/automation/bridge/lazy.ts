/** The automation bridge's editor, tools, and handlers, loaded on the first automated call. */
export { createAutomationCommandHandlers } from './handlers'
export { makeFigmaFromStore } from './figma-factory'
export { createAutomationToolHandler } from './tool-handlers'
export { resolveAutomationTarget } from './target'
export { automationFiles, connectAutomation } from './server'
export { isToolError, runEditorTool } from '@/app/ai/tools/runner'
export { prepareAutomationTarget, stripAutomationTargetArgs } from './target'
