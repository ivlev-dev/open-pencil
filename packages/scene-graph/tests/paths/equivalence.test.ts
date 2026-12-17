import { describe, expect, test } from 'bun:test'

import type { VectorSegment, VectorVertex } from '@open-pencil/scene-graph'
import {
  addLoopToPath,
  addOpenSegmentsToPath,
  addRegionToPath,
  buildChains,
  svgPathSink,
  type PathSink
} from '@open-pencil/scene-graph/paths'

interface RoundedCorner {
  start: VectorVertex
  end: VectorVertex
  handleIn: VectorVertex
  handleOut: VectorVertex
}

function addSegmentDirectedOld(
  path: PathSink,
  seg: VectorSegment,
  vertices: VectorVertex[],
  forward: boolean
): void {
  const p0 = forward ? vertices[seg.start] : vertices[seg.end]
  const p3 = forward ? vertices[seg.end] : vertices[seg.start]
  const ts = seg.tangentStart
  const te = seg.tangentEnd
  const isLine = ts.x === 0 && ts.y === 0 && te.x === 0 && te.y === 0
  if (isLine) path.lineTo(p3.x, p3.y)
  else if (forward) path.cubicTo(p0.x + ts.x, p0.y + ts.y, p3.x + te.x, p3.y + te.y, p3.x, p3.y)
  else path.cubicTo(p0.x + te.x, p0.y + te.y, p3.x + ts.x, p3.y + ts.y, p3.x, p3.y)
}

function addChainFromOld(
  path: PathSink,
  start: number,
  chain: readonly number[],
  segments: VectorSegment[],
  vertices: VectorVertex[]
): void {
  path.moveTo(vertices[start].x, vertices[start].y)
  let current = start
  for (const index of chain) {
    const seg = segments[index]
    const forward = seg.start === current
    current = forward ? seg.end : seg.start
    addSegmentDirectedOld(path, seg, vertices, forward)
  }
}

function walkLoopOld(loop: number[], segments: VectorSegment[]) {
  if (loop.length === 0) return { runs: [], closed: false }
  const first = segments[loop[0]]
  const second = loop.length > 1 ? segments[loop[1]] : null
  const secondMeetsStart = second?.start === first.start || second?.end === first.start
  const secondMeetsEnd = second?.start === first.end || second?.end === first.end
  const start = !second || secondMeetsEnd || !secondMeetsStart ? first.start : first.end
  let current = start
  let run = { start, segments: [] as number[] }
  const runs = [run]
  for (const index of loop) {
    const segment = segments[index]
    if (segment.start !== current && segment.end !== current) {
      run = { start: segment.start, segments: [] }
      runs.push(run)
      current = segment.start
    }
    run.segments.push(index)
    current = segment.start === current ? segment.end : segment.start
  }
  return { runs, closed: runs.length === 1 && current === start }
}

function buildChainsOld(segments: VectorSegment[]) {
  if (segments.length === 0) return []
  const adj = new Map<number, number[]>()
  for (let i = 0; i < segments.length; i++) {
    const s = segments[i]
    const startList = adj.get(s.start) ?? []
    startList.push(i)
    adj.set(s.start, startList)
    const endList = adj.get(s.end) ?? []
    endList.push(i)
    adj.set(s.end, endList)
  }
  const visited = new Set<number>()
  const chains: { start: number; segments: number[] }[] = []
  const degree1 = [...adj.entries()].filter(([, segs]) => segs.length === 1).map(([v]) => v)
  const startVertices = [...degree1, ...segments.map((segment) => segment.start)]
  for (const startVertex of startVertices) {
    let current = startVertex
    const chain: number[] = []
    for (;;) {
      const segs = adj.get(current)
      if (!segs) break
      const nextSeg = segs.find((s) => !visited.has(s))
      if (nextSeg === undefined) break
      visited.add(nextSeg)
      chain.push(nextSeg)
      const seg = segments[nextSeg]
      current = seg.start === current ? seg.end : seg.start
    }
    const start = chain.length === 1 ? segments[chain[0]].start : startVertex
    if (chain.length > 0) chains.push({ start, segments: chain })
  }
  return chains
}

function isStraightOld(seg: VectorSegment): boolean {
  const { tangentStart: ts, tangentEnd: te } = seg
  return ts.x === 0 && ts.y === 0 && te.x === 0 && te.y === 0
}

function roundedCornerOld(
  from: VectorVertex,
  corner: VectorVertex,
  after: VectorVertex,
  radius: number
): RoundedCorner | null {
  const inLength = Math.hypot(corner.x - from.x, corner.y - from.y)
  const outLength = Math.hypot(after.x - corner.x, after.y - corner.y)
  if (radius <= 0 || inLength === 0 || outLength === 0) return null
  const inDir = { x: (corner.x - from.x) / inLength, y: (corner.y - from.y) / inLength }
  const outDir = { x: (after.x - corner.x) / outLength, y: (after.y - corner.y) / outLength }
  const turn = Math.acos(Math.max(-1, Math.min(1, inDir.x * outDir.x + inDir.y * outDir.y)))
  if (turn <= 1e-6) return null
  const reach = Math.min(radius * Math.tan(turn / 2), inLength / 2, outLength / 2)
  const handle = (4 / 3) * Math.tan(turn / 4) * (reach / Math.tan(turn / 2))
  const start = { x: corner.x - inDir.x * reach, y: corner.y - inDir.y * reach }
  const end = { x: corner.x + outDir.x * reach, y: corner.y + outDir.y * reach }
  return {
    start,
    end,
    handleIn: { x: start.x + inDir.x * handle, y: start.y + inDir.y * handle },
    handleOut: { x: end.x - outDir.x * handle, y: end.y - outDir.y * handle }
  }
}

function addChainToPathOld(
  path: PathSink,
  chain: { start: number; segments: number[] },
  segments: VectorSegment[],
  vertices: VectorVertex[],
  cornerRadius: number
): void {
  const order = [chain.start]
  for (const segIdx of chain.segments) {
    const seg = segments[segIdx]
    order.push(seg.start === order[order.length - 1] ? seg.end : seg.start)
  }
  const closed = chain.segments.length > 2 && order[order.length - 1] === chain.start
  const cornerAt = (index: number): RoundedCorner | null => {
    const incoming = segments[chain.segments[index - 1]]
    const outgoing = segments[chain.segments[index % chain.segments.length]]
    if (!isStraightOld(incoming) || !isStraightOld(outgoing)) return null
    const corner = vertices[order[index]]
    return roundedCornerOld(
      vertices[order[index - 1]],
      corner,
      vertices[order[(index % chain.segments.length) + 1]],
      corner.cornerRadius ?? cornerRadius
    )
  }
  const wrap = closed ? cornerAt(chain.segments.length) : null
  const begin = wrap?.end ?? vertices[chain.start]
  path.moveTo(begin.x, begin.y)
  for (let index = 0; index < chain.segments.length; index++) {
    const corner = index === chain.segments.length - 1 ? wrap : cornerAt(index + 1)
    if (corner) {
      path.lineTo(corner.start.x, corner.start.y)
      path.cubicTo(
        corner.handleIn.x,
        corner.handleIn.y,
        corner.handleOut.x,
        corner.handleOut.y,
        corner.end.x,
        corner.end.y
      )
      continue
    }
    const seg = segments[chain.segments[index]]
    addSegmentDirectedOld(path, seg, vertices, seg.start === order[index])
  }
  if (closed) path.close()
}

function addOpenOld(
  path: PathSink,
  segments: VectorSegment[],
  vertices: VectorVertex[],
  cornerRadius = 0
): void {
  const visited = new Set<number>()
  for (const chain of buildChainsOld(segments)) {
    for (const segIdx of chain.segments) visited.add(segIdx)
    addChainToPathOld(path, chain, segments, vertices, cornerRadius)
  }
  for (let i = 0; i < segments.length; i++) {
    if (visited.has(i)) continue
    const seg = segments[i]
    path.moveTo(vertices[seg.start].x, vertices[seg.start].y)
    addSegmentDirectedOld(path, seg, vertices, true)
  }
}

function addLoopOld(
  path: PathSink,
  loop: number[],
  segments: VectorSegment[],
  vertices: VectorVertex[]
): void {
  const { runs, closed } = walkLoopOld(loop, segments)
  for (const run of runs) addChainFromOld(path, run.start, run.segments, segments, vertices)
  if (closed) path.close()
}

function draw(commands: (path: PathSink) => void): string {
  const parts: string[] = []
  commands(svgPathSink(parts, (value) => value))
  return parts.join('')
}

const zero = { x: 0, y: 0 }
const line = (start: number, end: number): VectorSegment => ({
  start,
  end,
  tangentStart: zero,
  tangentEnd: zero
})

let seed = 0x13579bdf
function rnd(): number {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
  return seed / 4294967296
}
function pick<T>(items: readonly T[]): T {
  return items[Math.floor(rnd() * items.length)]
}

function randomGeometry(): { vertices: VectorVertex[]; segments: VectorSegment[] } {
  const vertexCount = 2 + Math.floor(rnd() * 9)
  const vertices: VectorVertex[] = []
  for (let i = 0; i < vertexCount; i++) {
    const vertex: VectorVertex = { x: Math.floor(rnd() * 5) * 20, y: Math.floor(rnd() * 5) * 20 }
    if (rnd() < 0.2) vertex.cornerRadius = pick([0, 5, 12])
    vertices.push(vertex)
  }
  const segmentCount = Math.floor(rnd() * 14)
  const segments: VectorSegment[] = []
  for (let i = 0; i < segmentCount; i++) {
    const straight = rnd() < 0.7
    segments.push({
      start: Math.floor(rnd() * vertexCount),
      end: Math.floor(rnd() * vertexCount),
      tangentStart: straight ? zero : { x: pick([4, -3]), y: pick([0, 5]) },
      tangentEnd: straight ? zero : { x: pick([-4, 2]), y: pick([0, -5]) }
    })
  }
  return { vertices, segments }
}

describe('chain and contour drawing matches the previous walker', () => {
  test('on open runs, reversed segments, loops, junctions, self-loops and corner radii', () => {
    const cases: { vertices: VectorVertex[]; segments: VectorSegment[] }[] = [
      {
        vertices: [
          { x: 0, y: 0 },
          { x: 100, y: 0 },
          { x: 100, y: 100 },
          { x: 0, y: 100 }
        ],
        segments: [line(0, 1), line(1, 2), line(2, 3), line(3, 0)]
      },
      {
        vertices: [
          { x: 0, y: 0 },
          { x: 100, y: 0 },
          { x: 100, y: 100 },
          { x: 0, y: 100 }
        ],
        segments: [line(2, 1), line(0, 1), line(2, 3)]
      },
      {
        vertices: [
          { x: 0, y: 0 },
          { x: 10, y: 0 },
          { x: 0, y: 10 },
          { x: 10, y: 10 }
        ],
        segments: [line(0, 1), line(0, 1), line(0, 2), line(2, 3), line(3, 0), line(2, 2)]
      },
      {
        vertices: [
          { x: 0, y: 0, cornerRadius: 8 },
          { x: 100, y: 0 },
          { x: 100, y: 100 },
          { x: 0, y: 100 }
        ],
        segments: [
          line(0, 1),
          { start: 1, end: 2, tangentStart: { x: 0, y: 0 }, tangentEnd: { x: 0, y: 0 } },
          line(2, 3),
          line(3, 0)
        ]
      }
    ]
    for (const { vertices, segments } of cases) {
      expect(buildChains(segments)).toEqual(buildChainsOld(segments))
      for (const radius of [0, 8, 24]) {
        expect(draw((path) => addOpenSegmentsToPath(path, segments, vertices, radius))).toBe(
          draw((path) => addOpenOld(path, segments, vertices, radius))
        )
      }
      // Every contiguous loop and a shuffled loop run through the same drawing.
      const loop = segments.map((_, index) => index)
      for (const candidate of [loop, [...loop].reverse(), [3, 1, 0, 2]]) {
        const valid = candidate.filter((index) => index < segments.length)
        expect(draw((path) => addLoopToPath(path, valid, segments, vertices))).toBe(
          draw((path) => addLoopOld(path, valid, segments, vertices))
        )
      }
      expect(
        draw((path) =>
          addRegionToPath(path, { loops: [loop.filter((i) => i % 2 === 0)] }, segments, vertices)
        )
      ).toBe(
        draw((path) =>
          addRegionToPathOld(path, { loops: [loop.filter((i) => i % 2 === 0)] }, segments, vertices)
        )
      )
    }
  })

  test('on a deterministic fuzz corpus of small networks', () => {
    for (let iteration = 0; iteration < 120; iteration++) {
      const { vertices, segments } = randomGeometry()
      expect(buildChains(segments)).toEqual(buildChainsOld(segments))
      for (const radius of [0, 10]) {
        expect(draw((path) => addOpenSegmentsToPath(path, segments, vertices, radius))).toBe(
          draw((path) => addOpenOld(path, segments, vertices, radius))
        )
      }
      if (segments.length === 0) continue
      const loop = Array.from({ length: Math.floor(rnd() * 5) }, () =>
        Math.floor(rnd() * segments.length)
      )
      expect(draw((path) => addLoopToPath(path, loop, segments, vertices))).toBe(
        draw((path) => addLoopOld(path, loop, segments, vertices))
      )
    }
  })
})

function addRegionToPathOld(
  path: PathSink,
  region: { loops: number[][] },
  segments: VectorSegment[],
  vertices: VectorVertex[]
): void {
  for (const loop of region.loops) addLoopOld(path, loop, segments, vertices)
}
