import { exposeAutomationRequests } from '@/app/browser-bridge'

/** Lets browser tests send MCP requests through the same handler the bridge uses. */
export function exposeAutomationTestRequests() {
  exposeAutomationRequests(async (...args) => {
    const { createAutomationCommandHandlers, makeFigmaFromStore } =
      await import('@/app/automation/bridge/lazy')
    return createAutomationCommandHandlers(makeFigmaFromStore).handleRequest(...args)
  })
}
