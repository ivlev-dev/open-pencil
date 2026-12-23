import { readFile } from 'node:fs/promises'

import { renderNodesToSVG } from '@open-pencil/core/io/formats/svg'
import { createFigDocumentSession } from '@open-pencil/fig'
import { loadFigDataDecompressor } from '@open-pencil/kiwi/fig/container'

interface SampleResult {
  scenario: string
  iterations: number
  mean_ms: number
  median_ms: number
  min_ms: number
  max_ms: number
  peak_rss_kb: number
}

interface FigSession {
  pages: Array<{ id: string; internalOnly: boolean }>
  graph: Parameters<typeof renderNodesToSVG>[0]
  loadPage: (id: string) => void
}

function parseArgs(argv: string[]): { runs: number; json: boolean } {
  let runs = 5
  let json = false
  for (let index = 0; index < argv.length; index++) {
    const argument = argv[index]
    if (argument === '--json') {
      json = true
    } else if (argument === '--runs') {
      const value = argv[++index]
      const parsed = Number(value)
      if (!Number.isInteger(parsed) || parsed < 1) throw new Error(`invalid --runs value: ${value}`)
      runs = parsed
    } else {
      throw new Error(`unknown argument: ${argument}`)
    }
  }
  return { runs, json }
}

function summarize(scenario: string, samples: number[], peakRssKb: number): SampleResult {
  const sorted = samples.toSorted((left, right) => left - right)
  const sum = sorted.reduce((total, value) => total + value, 0)
  const middle = Math.floor(sorted.length / 2)
  const median =
    sorted.length % 2 === 1 ? (sorted[middle] ?? 0) : ((sorted[middle - 1] ?? 0) + (sorted[middle] ?? 0)) / 2
  return {
    scenario,
    iterations: sorted.length,
    mean_ms: sum / sorted.length,
    median_ms: median,
    min_ms: sorted[0] ?? 0,
    max_ms: sorted[sorted.length - 1] ?? 0,
    peak_rss_kb: peakRssKb
  }
}

async function peakRssKb(): Promise<number> {
  try {
    const status = await readFile('/proc/self/status', 'utf8')
    const line = status.split('\n').find((entry) => entry.startsWith('VmHWM:'))
    const value = line?.split(/\s+/)[1]
    if (value) return Number(value)
  } catch {
    return Math.round(process.memoryUsage().rss / 1024)
  }
  return Math.round(process.memoryUsage().rss / 1024)
}

const { runs, json } = parseArgs(process.argv.slice(2))
const fixture = 'tests/fixtures/gold-preview.fig'
const bytes = new Uint8Array(await readFile(fixture))
await loadFigDataDecompressor()

const openSamples: number[] = []
let lastSession: FigSession | null = null
for (let run = 0; run < runs + 2; run++) {
  const start = performance.now()
  const session = createFigDocumentSession(bytes.slice().buffer, {
    derivedBounds: true,
    onUnresolvedProperty: () => {},
    onUnresolvedAssignment: () => {},
    onUnresolvedBinding: () => {},
    onUnsupportedVariableExpression: () => {},
    onMissingComponent: () => {},
    onCyclicComponent: () => {},
    onMissingSlotContent: () => {},
    onUnsupportedVariableType: () => {}
  })
  for (const page of session.pages) {
    if (!page.internalOnly) session.loadPage(page.id)
  }
  if (run >= 2) openSamples.push(performance.now() - start)
  lastSession = session as FigSession
}
if (!lastSession) throw new Error('fig session did not open')
const pages = lastSession.graph.getPages()
const page = pages[0]
if (!page) throw new Error('fig fixture has no page')
const nodeIds = page.childIds
const svgSamples: number[] = []
for (let run = 0; run < runs + 2; run++) {
  const start = performance.now()
  const svg = renderNodesToSVG(lastSession.graph, page.id, nodeIds)
  if (!svg) throw new Error('SVG export returned no output')
  if (run >= 2) svgSamples.push(performance.now() - start)
}
if (openSamples.length !== runs || svgSamples.length !== runs) throw new Error('missing samples')
const peakRss = await peakRssKb()
const results = [
  summarize('fig_open_fixture_ts', openSamples, peakRss),
  summarize('svg_export_fixture_ts', svgSamples, peakRss)
]
if (json) {
  console.log(JSON.stringify(results, null, 2))
} else {
  console.log('scenario                     iterations  mean_ms  median_ms  peak_rss_kb')
  for (const result of results) {
    console.log(
      `${result.scenario.padEnd(28)} ${String(result.iterations).padStart(10)} ${result.mean_ms
        .toFixed(2)
        .padStart(8)} ${result.median_ms.toFixed(2).padStart(10)} ${String(result.peak_rss_kb).padStart(11)}`
    )
  }
}
