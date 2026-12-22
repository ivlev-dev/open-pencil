import { expect, test } from 'bun:test'

import { exportFigFile } from '@open-pencil/core/io/formats/fig'
import { figCrateLocator, setFigCrateLocator, setFigCrateMode } from '@open-pencil/fig/crate'
import { initCodec } from '@open-pencil/kiwi/fig/codec'
import { SceneGraph } from '@open-pencil/scene-graph'

import { parseFigFile, parseFigFileViaWorker } from '#core/io/formats/fig/read'
import { releaseFigPopulationWorker } from '#core/kiwi/fig/population/client'

async function twoPageFile(): Promise<Uint8Array> {
  await initCodec()
  const source = new SceneGraph()
  source.createNode('TEXT', source.getPages()[0].id, { text: 'First' })
  source.createNode('TEXT', source.addPage('Second').id, { text: 'Second' })
  return exportFigFile(source)
}

test('the worker reports the page manifest from the Rust crate before opening the graph', async () => {
  const bytes = await twoPageFile()
  const expected: string[][] = []
  const reference = await parseFigFile(bytes.slice().buffer as ArrayBuffer, {
    populate: 'none',
    onPages: (pages) => expected.push(pages.map((page) => page.name))
  })
  releaseFigPopulationWorker(reference)

  let workerManifest: string[] | undefined
  let calls = 0
  const opened = await parseFigFileViaWorker(bytes.slice().buffer as ArrayBuffer, {
    populate: 'none',
    onPages: (pages) => {
      calls++
      workerManifest = pages.map((page) => page.name)
    }
  })
  try {
    expect(workerManifest).toEqual(expected[0])
    expect(calls).toBe(1)
  } finally {
    releaseFigPopulationWorker(opened)
  }
}, 30_000)

test('the worker falls back to the TypeScript manifest when the crate cannot load', async () => {
  const bytes = await twoPageFile()
  const previous = figCrateLocator()
  if (!previous) throw new Error('fig.wasm has no default location')
  setFigCrateLocator(() => 'file:///nonexistent/open-pencil/fig.wasm')
  let calls = 0
  let names: string[] | undefined
  let opened: SceneGraph | undefined
  try {
    opened = await parseFigFileViaWorker(bytes.slice().buffer as ArrayBuffer, {
      populate: 'none',
      onPages: (pages) => {
        calls++
        names = pages.map((page) => page.name)
      }
    })
    expect(names).toEqual(['Page 1', 'Second'])
    expect(calls).toBe(1)
  } finally {
    setFigCrateLocator(() => previous)
    if (opened) releaseFigPopulationWorker(opened)
  }
}, 30_000)

test('turning the crate off leaves the worker manifest to the TypeScript reader', async () => {
  const bytes = await twoPageFile()
  const previous = figCrateLocator()
  if (!previous) throw new Error('fig.wasm has no default location')
  setFigCrateMode('off')
  setFigCrateLocator(() => 'file:///nonexistent/open-pencil/fig.wasm')
  let calls = 0
  let names: string[] | undefined
  let opened: SceneGraph | undefined
  try {
    opened = await parseFigFileViaWorker(bytes.slice().buffer as ArrayBuffer, {
      populate: 'none',
      onPages: (pages) => {
        calls++
        names = pages.map((page) => page.name)
      }
    })
    expect(names).toEqual(['Page 1', 'Second'])
    expect(calls).toBe(1)
  } finally {
    setFigCrateMode('auto')
    setFigCrateLocator(() => previous)
    if (opened) releaseFigPopulationWorker(opened)
  }
}, 30_000)
