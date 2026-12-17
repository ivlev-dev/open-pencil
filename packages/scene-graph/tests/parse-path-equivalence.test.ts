import { describe, expect, test } from 'bun:test'

import svgpath from 'svgpath'

import type {
  VectorNetwork,
  VectorRegion,
  VectorSegment,
  VectorVertex
} from '@open-pencil/scene-graph'
import {
  parsePluginVectorPath,
  parseSVGPath,
  parseSVGPathData,
  parseVectorPathData,
  type SVGPathParseResult,
  type VectorPathWindingRule
} from '@open-pencil/scene-graph/parse-path'
import { asDouble } from '@open-pencil/test-support/doubles'

/** The previous `svgpath`-based parser this file keeps as its equivalence oracle. */
type RefSegment = [string, ...number[]]

interface RefSVGPath {
  err?: string
  segments: RefSegment[]
  abs(): RefSVGPath
  unshort(): RefSVGPath
  unarc(): RefSVGPath
  iterate(
    iterator: (segment: RefSegment, index: number, x: number, y: number) => void,
    keepLazyStack?: boolean
  ): RefSVGPath
}

const parsePathWithSVGPath = asDouble<(path: string) => RefSVGPath>(svgpath)
const CLOSING_ROUNDING = 1e-6

function referenceParse(
  d: string,
  windingRule: VectorPathWindingRule,
  options: { includeOpenRegions: boolean; strictCommands: boolean }
): SVGPathParseResult {
  const vertices: VectorVertex[] = []
  const segments: VectorSegment[] = []
  const subPaths: { startVertexIndex: number; segmentIndices: number[]; closed: boolean }[] = []
  let currentSubPath: {
    startVertexIndex: number
    segmentIndices: number[]
    closed: boolean
  } | null = null
  let cx = 0
  let cy = 0
  const vertexMap = new Map<string, number>()
  const uses: number[] = []
  function getOrCreateVertex(x: number, y: number): number {
    const key = `${x},${y}`
    const existing = vertexMap.get(key)
    if (existing !== undefined) return existing
    const idx = vertices.length
    vertices.push({ x, y })
    vertexMap.set(key, idx)
    return idx
  }
  function addSegment(
    x1: number,
    y1: number,
    x2: number,
    y2: number,
    tx1: number,
    ty1: number,
    tx2: number,
    ty2: number
  ): void {
    const startIdx = getOrCreateVertex(x1, y1)
    const endIdx = getOrCreateVertex(x2, y2)
    uses[startIdx] = (uses[startIdx] ?? 0) + 1
    uses[endIdx] = (uses[endIdx] ?? 0) + 1
    const segIdx = segments.length
    segments.push({
      start: startIdx,
      end: endIdx,
      tangentStart: { x: tx1 - x1, y: ty1 - y1 },
      tangentEnd: { x: tx2 - x2, y: ty2 - y2 }
    })
    if (currentSubPath) currentSubPath.segmentIndices.push(segIdx)
  }
  function addLine(x1: number, y1: number, x2: number, y2: number): void {
    addSegment(x1, y1, x2, y2, x1, y1, x2, y2)
  }
  function addCubic(
    x1: number,
    y1: number,
    cp1x: number,
    cp1y: number,
    cp2x: number,
    cp2y: number,
    x2: number,
    y2: number
  ): void {
    addSegment(x1, y1, x2, y2, cp1x, cp1y, cp2x, cp2y)
  }
  function closeOnStart(subPath: { startVertexIndex: number; segmentIndices: number[] }): void {
    const lastIndex = subPath.segmentIndices.at(-1)
    if (lastIndex === undefined) return
    const last = segments[lastIndex]
    if (last.end === subPath.startVertexIndex) return
    const stray = last.end
    last.end = subPath.startVertexIndex
    uses[subPath.startVertexIndex] = (uses[subPath.startVertexIndex] ?? 0) + 1
    uses[stray] = (uses[stray] ?? 0) - 1
    if ((uses[stray] ?? 0) > 0 || stray !== vertices.length - 1) return
    const point = vertices[stray]
    vertices.pop()
    uses.pop()
    vertexMap.delete(`${point.x},${point.y}`)
  }
  const parsed = parsePathWithSVGPath(d)
  const parseError = typeof parsed.err === 'string' && parsed.err ? parsed.err : null
  if (parseError) return { ok: false, error: parseError }
  if (options.strictCommands) {
    const unsupportedCommands = new Set<string>()
    parsed.iterate((segment) => {
      if (!['M', 'L', 'Q', 'C', 'Z'].includes(segment[0])) unsupportedCommands.add(segment[0])
    })
    const unsupportedCommand = unsupportedCommands.values().next().value
    if (unsupportedCommand !== undefined) {
      return { ok: false, error: `Unsupported path command ${unsupportedCommand}` }
    }
  }
  const normalized = parsed.abs().unshort().unarc()
  normalized.iterate((seg) => {
    const cmd = seg[0]
    if (cmd === 'M') {
      cx = seg[1]
      cy = seg[2]
      currentSubPath = {
        startVertexIndex: getOrCreateVertex(cx, cy),
        segmentIndices: [],
        closed: false
      }
      subPaths.push(currentSubPath)
    } else if (cmd === 'L') {
      addLine(cx, cy, seg[1], seg[2])
      cx = seg[1]
      cy = seg[2]
    } else if (cmd === 'H') {
      addLine(cx, cy, seg[1], cy)
      cx = seg[1]
    } else if (cmd === 'V') {
      addLine(cx, cy, cx, seg[1])
      cy = seg[1]
    } else if (cmd === 'C') {
      addCubic(cx, cy, seg[1], seg[2], seg[3], seg[4], seg[5], seg[6])
      cx = seg[5]
      cy = seg[6]
    } else if (cmd === 'Q') {
      const qx = seg[1]
      const qy = seg[2]
      const ex = seg[3]
      const ey = seg[4]
      const cp1x = cx + (2 / 3) * (qx - cx)
      const cp1y = cy + (2 / 3) * (qy - cy)
      const cp2x = ex + (2 / 3) * (qx - ex)
      const cp2y = ey + (2 / 3) * (qy - ey)
      addCubic(cx, cy, cp1x, cp1y, cp2x, cp2y, ex, ey)
      cx = ex
      cy = ey
    } else if (cmd === 'Z' || cmd === 'z') {
      if (currentSubPath) {
        const startVert = vertices[currentSubPath.startVertexIndex]
        const rounding =
          Math.abs(cx - startVert.x) <= CLOSING_ROUNDING &&
          Math.abs(cy - startVert.y) <= CLOSING_ROUNDING
        if (rounding) closeOnStart(currentSubPath)
        else addLine(cx, cy, startVert.x, startVert.y)
        currentSubPath.closed = true
        cx = startVert.x
        cy = startVert.y
      }
    }
  })
  const regions: VectorRegion[] = []
  const regionPaths = subPaths.filter(
    (subPath) =>
      windingRule !== 'NONE' &&
      subPath.segmentIndices.length > 0 &&
      (subPath.closed || options.includeOpenRegions)
  )
  if (regionPaths.length > 0 && windingRule !== 'NONE') {
    regions.push({
      windingRule,
      loops: regionPaths.map((subPath) => subPath.segmentIndices)
    })
  }
  const network: VectorNetwork = { vertices, segments, regions }
  return { ok: true, network }
}

const REPRESENTATIVE_PATHS = [
  '',
  ' ',
  'M0 0',
  'M0 0L10 0L10 10L0 10Z',
  'm0 0l10 0l0 10l-10 0z',
  'M0 0H10V10H0Z',
  'M0 0 C5 0 10 5 10 10 S20 20 20 10',
  'M0 0 C5 0 10 5 10 10 S20 20 20 10 S30 0 40 10',
  'M0 0 Q10 10 20 0',
  'M0 0 Q10 10 20 0 T40 0 T60 10',
  'M0 0 Q10 10 20 0 S30 30 40 10',
  'M10 0 A10 10 0 0 1 0 10',
  'M10 0 a10 10 0 0 1 -10 10',
  'M0 0 A0 0 0 0 0 10 10',
  'M0 0 A5 5 0 1 0 0 0',
  'M0 0 A5 5 0 0110 10',
  'M12 0H306A12 12 0 0 1 318 12V68A12 12 0 0 1 306 80H12A12 12 0 0 1 0 68V12A12 12 0 0 1 12 0Z',
  'M0 0 10 10 20 0',
  'm0 0 10 10 20 0',
  'm10 10 5 0 0 5z m20 0 5 0z',
  'M0 0 L5 5 L0.0000001 0 L5 5 L0.0000001 0 Z',
  'M0 0L0.0005 0L0 0.0005Z',
  'M0 0 L1,2 L3,,4',
  'M0 0 L1 2,',
  'M0 0 L',
  'L0 0',
  'Z',
  'M0 0Z10',
  'M0 0 C1 2 3 4 5 6 7 8 9 10 11 12',
  'M0 0 L.5.5 L-.5-.5 L+1+2',
  'M0 0 L1e2 2E-1 L01 02 L1. 2.',
  'M0 0 L. 2',
  'M0 0 e10 10',
  'M0 0 L5 5 l2.5-1.5 q5 5 10 0 t10 0 s5 5 10 0 c1 2 3 4 5 6 7 8 9 10 11 12 z',
  'M0 0 A5 5 0 0 1 10 10 A5 5 0 0 1 20 0 A10 10 0 1 1 0 0 Z'
]

function expectMatchesReference(
  d: string,
  windingRule: VectorPathWindingRule,
  options: { includeOpenRegions: boolean; strictCommands: boolean }
): void {
  if (options.strictCommands) {
    const expected = referenceParse(d, windingRule, {
      includeOpenRegions: windingRule !== 'NONE',
      strictCommands: true
    })
    expect(parsePluginVectorPath(d, windingRule)).toEqual(expected)
    return
  }
  if (windingRule === 'NONE') {
    const expected = referenceParse(d, 'NONE', {
      includeOpenRegions: true,
      strictCommands: false
    })
    expect(parseVectorPathData(d, 'NONE')).toEqual(expected)
    return
  }
  const expected = referenceParse(d, windingRule, {
    includeOpenRegions: options.includeOpenRegions,
    strictCommands: false
  })
  expect(
    parseSVGPathData(d, windingRule, { includeOpenRegions: options.includeOpenRegions })
  ).toEqual(expected)
}

describe('parseSVGPathData matches the svgpath-based parser', () => {
  test('on absolute and relative commands, smooth curves, arcs, closures and errors', () => {
    for (const d of REPRESENTATIVE_PATHS) {
      expectMatchesReference(d, 'NONZERO', { includeOpenRegions: false, strictCommands: false })
      expectMatchesReference(d, 'EVENODD', { includeOpenRegions: true, strictCommands: false })
      expectMatchesReference(d, 'NONZERO', { includeOpenRegions: true, strictCommands: true })
      expectMatchesReference(d, 'NONE', { includeOpenRegions: true, strictCommands: false })
    }
  })

  test('on a deterministic fuzz corpus of mixed SVG path syntax', () => {
    let seed = 0x5eed1234
    const rnd = (): number => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
      return seed / 4294967296
    }
    const pick = <T>(items: readonly T[]): T => items[Math.floor(rnd() * items.length)]
    const arity: Record<string, number> = {
      M: 2,
      m: 2,
      L: 2,
      l: 2,
      H: 1,
      h: 1,
      V: 1,
      v: 1,
      C: 6,
      c: 6,
      S: 4,
      s: 4,
      Q: 4,
      q: 4,
      T: 2,
      t: 2,
      A: 7,
      a: 7,
      Z: 0,
      z: 0
    }
    const commands = Object.keys(arity)
    const number = (): string => {
      const kind = rnd()
      if (kind < 0.3) return String(Math.floor(rnd() * 40) - 20)
      if (kind < 0.55) return (rnd() * 60 - 30).toFixed(1 + Math.floor(rnd() * 3))
      if (kind < 0.65) return `.${String(Math.floor(rnd() * 100) + 1)}`
      if (kind < 0.75) return pick(['-0', '0', '+5', '1e2', '1.5e-1'])
      if (kind < 0.85) return (rnd() * 200 - 100).toFixed(4)
      return String(Math.floor(rnd() * 9))
    }
    const list = (count: number, flags: number[] = []): string => {
      const parts: string[] = []
      for (let i = 0; i < count; i++) {
        if (i > 0) parts.push(pick([' ', ',', ', ', '  ', '\n', '\t']))
        if (flags.includes(i)) parts.push(pick(['0', '1']))
        else parts.push(number())
      }
      return parts.join('')
    }
    for (let iteration = 0; iteration < 180; iteration++) {
      let d = pick(['M', 'm']) + list(2)
      const extra = Math.floor(rnd() * 7)
      for (let i = 0; i < extra; i++) {
        const command = pick(commands)
        const count = arity[command] ?? 0
        d += pick([' ', '\n', '']) + command
        if (command === 'Z' || command === 'z') continue
        d += pick([' ', ''])
        if (command.toLowerCase() === 'a') d += list(count, [3, 4])
        else d += list(count)
        if (rnd() < 0.2) {
          d += pick([' ', ',', ''])
          if (command.toLowerCase() === 'a') d += list(count, [3, 4])
          else d += list(count)
        }
      }
      expectMatchesReference(d, 'NONZERO', { includeOpenRegions: false, strictCommands: false })
      expectMatchesReference(d, 'EVENODD', { includeOpenRegions: true, strictCommands: false })
      expectMatchesReference(d, 'NONZERO', { includeOpenRegions: true, strictCommands: true })
    }
  })

  test('keeps the leading-command and strict-command error messages', () => {
    expect(parseSVGPathData('M 0 0 L', 'NONZERO', { includeOpenRegions: false })).toEqual({
      ok: false,
      error: 'SvgPath: missed param (at pos 7)'
    })
    expect(parseSVGPath('M 0 0 L')).toEqual({ vertices: [], segments: [], regions: [] })
    expect(parsePluginVectorPath('m 0 0 l 10 0', 'NONZERO')).toEqual({
      ok: false,
      error: 'Unsupported path command l'
    })
    expect(parseVectorPathData('m 0 0 l 10 0', 'NONZERO')).toEqual(
      referenceParse('m 0 0 l 10 0', 'NONZERO', {
        includeOpenRegions: true,
        strictCommands: false
      })
    )
  })

  test('matches the svgpath pipeline on non-NONE parseSVGPathData windings', () => {
    for (const d of ['M0 0L10 0L10 10Z', 'M0 0H10V10H0', 'M10 0A10 10 0 0 1 0 10Z']) {
      for (const windingRule of ['NONZERO', 'EVENODD'] as const) {
        for (const includeOpenRegions of [false, true]) {
          const expected = referenceParse(d, windingRule, {
            includeOpenRegions,
            strictCommands: false
          })
          const actual = parseSVGPathData(d, windingRule, { includeOpenRegions })
          expect(actual).toEqual(expected)
        }
      }
    }
  })
})
