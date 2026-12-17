import { describe, expect, test } from 'bun:test'

import { acpAgentFor } from '#core/ai/agents'

describe('acpAgentFor', () => {
  test('finds the agent an acp: provider ID names', () => {
    expect(acpAgentFor('acp:codex')?.id).toBe('codex')
    expect(acpAgentFor('acp:claude-code')?.id).toBe('claude-code')
    expect(acpAgentFor('acp:opencode')).toMatchObject({
      id: 'opencode',
      name: 'OpenCode',
      command: 'opencode',
      args: ['acp'],
      setupURL: 'https://opencode.ai/docs/',
      installCommand: 'curl -fsSL https://opencode.ai/v2/install | bash',
      windowsInstallCommand: null,
      signInCommand: 'opencode auth login',
      resumesSessions: true
    })
    expect(acpAgentFor('acp:opencode')?.signIn).toBeUndefined()
    expect(acpAgentFor('acp:opencode')?.adapterPackage).toBeUndefined()
  })

  test('rejects anything but an exact acp: provider ID', () => {
    for (const providerID of ['codex', 'xacp:codex', 'acp:codex ', 'acp:', 'acp:unknown', 'openai'])
      expect(acpAgentFor(providerID)).toBeUndefined()
  })
})
