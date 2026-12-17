import { describe, expect, test } from 'bun:test'

import { codingAgentSetupPrompt } from '@/app/ai/agents/setup/prompt'

describe('coding agent setup prompt', () => {
  test('tells Cursor to install from its guide and to start and sign in with cursor-agent', () => {
    const prompt = codingAgentSetupPrompt('cursor')
    expect(prompt).toContain(
      'If `cursor-agent` is not on my PATH, install Cursor from https://cursor.com/docs/cli/installation'
    )
    expect(prompt).toContain('which cursor-agent')
    expect(prompt).toContain('`cursor-agent login`')
  })

  test('gives an npm-installed agent its install command', () => {
    expect(codingAgentSetupPrompt('gemini-cli')).toContain(
      'install it: `npm i -g @google/gemini-cli`'
    )
  })

  test('gives Antigravity CLI the installer for the platform', () => {
    const macOS = codingAgentSetupPrompt('antigravity', 'Mozilla/5.0 (Macintosh)')
    const windows = codingAgentSetupPrompt('antigravity', 'Mozilla/5.0 (Windows NT 10.0)')
    expect(macOS).toContain(
      'install it: `curl -fsSL https://antigravity.google/cli/install.sh | bash`'
    )
    expect(windows).toContain('install it: `irm https://antigravity.google/cli/install.ps1 | iex`')
  })

  test('tells OpenCode to install V2 and sign in from the terminal', () => {
    const prompt = codingAgentSetupPrompt('opencode')
    expect(prompt).toContain('install it: `curl -fsSL https://opencode.ai/v2/install | bash`')
    expect(prompt).toContain('`opencode auth login`')
    expect(prompt).toContain('#opencode')
  })

  test('points OpenCode on Windows to its installation guide instead of the POSIX installer', () => {
    const prompt = codingAgentSetupPrompt('opencode', 'Mozilla/5.0 (Windows NT 10.0)')
    expect(prompt).toContain('install OpenCode from https://opencode.ai/docs/')
    expect(prompt).not.toContain('curl -fsSL')
  })
})
