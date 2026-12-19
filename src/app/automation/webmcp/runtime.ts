import type { ToolDef } from '@open-pencil/core/tools'

import type { EditorStore } from '@/app/editor/active-store'
import { getTabById, getTabForStore } from '@/app/tabs'

import { webmcpMode } from './preferences'
import { createWebMCPRuntimeService } from './service'

const service = createWebMCPRuntimeService()
export const webmcpRuntime = service.state

/** Browser-native tools reuse the same editor targeting and handlers as remote MCP. */
export function startWebMCP(getStore: () => EditorStore): () => void {
  return service.start(
    typeof document === 'undefined' ? undefined : document.modelContext,
    webmcpMode,
    () => ({
      execute: async (def: ToolDef, args: Record<string, unknown>, signal: AbortSignal) => {
        signal.throwIfAborted()
        const store = getStore()
        if (getTabForStore(store)?.kind !== 'document') {
          throw new Error('Open a document before using WebMCP tools')
        }
        const {
          runEditorTool,
          makeFigmaFromStore,
          resolveAutomationTarget,
          createAutomationToolHandler
        } = await import('@/app/automation/bridge/lazy')
        const target = resolveAutomationTarget(store, undefined)
        if (def.mutates) {
          return {
            ok: true,
            result: await runEditorTool({
              store: target.store,
              figma: makeFigmaFromStore(target.store, target.pageId),
              def,
              args,
              source: 'WebMCP',
              signal,
              isLive: () => getTabById(target.documentId)?.store === target.store
            })
          }
        }
        return createAutomationToolHandler(makeFigmaFromStore)(target, { name: def.name, args })
      }
    })
  )
}
