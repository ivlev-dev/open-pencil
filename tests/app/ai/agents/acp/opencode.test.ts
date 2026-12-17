import { describe, expect, test } from 'bun:test'

import type { SessionUpdate, ToolCallUpdate } from '@agentclientprotocol/sdk/unstable'
import { readUIMessageStream, type UIMessage, type UIMessageChunk } from 'ai'

import type { ACPAgentDef, ACPAgentID } from '@open-pencil/core/constants'
import { appendAll } from '@open-pencil/std/arrays'
import { expectDefined } from '@open-pencil/test-support/assert'

import { createUpdateMapper } from '@/app/ai/agents/acp/events'
import { formatConnectionError } from '@/app/ai/agents/acp/session'

async function transcript(
  updates: SessionUpdate[],
  agentID: ACPAgentID | null
): Promise<UIMessage['parts']> {
  const mapper = createUpdateMapper('turn', agentID)
  const chunks: UIMessageChunk[] = [{ type: 'start' }, { type: 'start-step' }]
  for (const update of updates) appendAll(chunks, mapper.map(update))
  appendAll(chunks, [
    ...mapper.end(),
    { type: 'finish-step' },
    { type: 'finish', finishReason: 'stop' }
  ])
  const stream = new ReadableStream<UIMessageChunk>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(chunk)
      controller.close()
    }
  })
  let message: UIMessage | undefined
  for await (const next of readUIMessageStream({ stream })) message = next
  return (message?.parts ?? []).filter((part) => part.type !== 'step-start')
}

function opencodeCall(id: string, name: string | null | undefined, title: string): SessionUpdate {
  return {
    sessionUpdate: 'tool_call',
    toolCallId: id,
    ...(name === undefined ? {} : { name }),
    title,
    kind: 'other',
    status: 'pending',
    rawInput: {}
  }
}

function opencodeUpdate(id: string, fields: Omit<ToolCallUpdate, 'toolCallId'>): SessionUpdate {
  return { sessionUpdate: 'tool_call_update', toolCallId: id, ...fields }
}

const jsonContent = (value: unknown) => [
  { type: 'content' as const, content: { type: 'text' as const, text: JSON.stringify(value) } }
]

function outputOf(part: UIMessage['parts'][number]): unknown {
  return 'output' in part ? part.output : undefined
}

function typeOf(part: UIMessage['parts'][number]): string | null {
  return 'toolCallId' in part ? part.type : null
}

describe('OpenCode tool calls in the chat', () => {
  test('a foreign name wins over an OpenPencil-looking title', async () => {
    const [foreign, child, exact] = await transcript(
      [
        opencodeCall('oc-1', 'bash', 'open-pencil_get_node'),
        opencodeUpdate('oc-1', {
          status: 'completed',
          content: jsonContent({ id: '1:2' }),
          rawOutput: { metadata: {} }
        }),
        opencodeCall('oc-2', undefined, 'Child: open-pencil_get_node'),
        opencodeUpdate('oc-2', {
          status: 'completed',
          content: jsonContent({ id: '1:2' }),
          rawOutput: { metadata: {} }
        }),
        opencodeCall('oc-3', undefined, 'open-pencil_get_node'),
        opencodeUpdate('oc-3', {
          status: 'completed',
          content: jsonContent({ id: '1:2' }),
          rawOutput: { metadata: {} }
        })
      ],
      'opencode'
    )
    // A foreign tool shows by its own programmatic name, not as an OpenPencil tool.
    expect(typeOf(expectDefined(foreign, 'foreign call'))).toBe('tool-bash')
    expect(outputOf(expectDefined(foreign, 'foreign call'))).toBe(JSON.stringify({ id: '1:2' }))
    // A child session's prefixed title is not OpenPencil's own tool either.
    expect(outputOf(expectDefined(child, 'child call'))).toBe(JSON.stringify({ id: '1:2' }))
    // Only an exact own title without a name is read as OpenPencil's tool.
    expect(typeOf(expectDefined(exact, 'exact call'))).toBe('tool-get_node')
    expect(outputOf(expectDefined(exact, 'exact call'))).toEqual({ id: '1:2' })
  })

  test('another agent does not get OpenCode conventions from a name or title', async () => {
    const [named, titled] = await transcript(
      [
        opencodeCall('c-1', 'open-pencil_get_node', 'open-pencil_get_node'),
        opencodeUpdate('c-1', {
          status: 'completed',
          content: jsonContent({ id: '1:2' }),
          rawOutput: { metadata: { parsed: true } }
        }),
        opencodeCall('c-2', undefined, 'open-pencil_get_node'),
        opencodeUpdate('c-2', {
          status: 'completed',
          content: jsonContent({ id: '1:2' }),
          rawOutput: { metadata: { parsed: true } }
        })
      ],
      'claude-code'
    )
    expect(outputOf(expectDefined(named, 'named call'))).toEqual({ metadata: { parsed: true } })
    expect(outputOf(expectDefined(titled, 'titled call'))).toEqual({ metadata: { parsed: true } })
  })
})

describe('OpenCode connection errors', () => {
  test('auth required names a terminal sign-in command when the agent has one', () => {
    const opencode: ACPAgentDef = {
      id: 'opencode',
      name: 'OpenCode',
      command: 'opencode',
      args: ['acp'],
      signInCommand: 'opencode auth login'
    }
    const msg = formatConnectionError(
      { code: -32000, message: 'Authentication required' },
      opencode
    )
    expect(msg).toContain('opencode auth login')
    expect(msg).not.toContain('Set up AI')
  })
})
