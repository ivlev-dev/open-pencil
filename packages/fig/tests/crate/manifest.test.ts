import { expect, spyOn, test } from 'bun:test'

import {
  figCrateLocator,
  loadFigCrateModule,
  readFigCrateManifest,
  setFigCrateLocator,
  setFigCrateMode,
  tryReadFigCrateManifest
} from '#fig/crate/index'
import { createArchiveDocumentReader } from '#fig/document/read'

import { readFixtureBytes } from '@open-pencil/test-support/paths'

const FIXTURES = [
  'gold-preview.fig',
  'slots.fig',
  'circle-text.fig',
  'variable-override-precedence.fig'
]

test.each(FIXTURES)(
  'the Rust crate reads the pages of %s as the TypeScript reader lists them',
  async (fixture) => {
    const bytes = readFixtureBytes(fixture)
    const opened = createArchiveDocumentReader(new Uint8Array(bytes).buffer, new Set())
    const expected = opened.reader.pages.map((page) => ({
      sourceId: page.id,
      name: page.name,
      position: page.position,
      internalOnly: page.internalOnly
    }))
    expect(await readFigCrateManifest(bytes)).toEqual(expected)
  }
)

test('the crate module is compiled once per thread', async () => {
  const first = await loadFigCrateModule()
  const second = await loadFigCrateModule()
  expect(first).toBeInstanceOf(WebAssembly.Module)
  expect(second).toBe(first)
})

test('an unavailable module falls back to the TypeScript reader', async () => {
  const fixture = readFixtureBytes('gold-preview.fig')
  const previous = figCrateLocator()
  if (!previous) throw new Error('fig.wasm has no default location')
  const warn = spyOn(console, 'warn').mockImplementation(() => undefined)
  try {
    setFigCrateLocator(() => 'file:///nonexistent/open-pencil/fig.wasm')
    await expect(tryReadFigCrateManifest(fixture)).resolves.toBeNull()
  } finally {
    setFigCrateLocator(() => previous)
    warn.mockRestore()
  }
  expect(await readFigCrateManifest(fixture)).toHaveLength(2)
})

test('turning the crate off leaves the TypeScript reader to read the manifest', async () => {
  const fixture = readFixtureBytes('gold-preview.fig')
  const previous = figCrateLocator()
  if (!previous) throw new Error('fig.wasm has no default location')
  setFigCrateMode('off')
  try {
    setFigCrateLocator(() => 'file:///nonexistent/open-pencil/fig.wasm')
    await expect(tryReadFigCrateManifest(fixture)).resolves.toBeNull()
  } finally {
    setFigCrateMode('auto')
    setFigCrateLocator(() => previous)
  }
  expect(await readFigCrateManifest(fixture)).toHaveLength(2)
})
