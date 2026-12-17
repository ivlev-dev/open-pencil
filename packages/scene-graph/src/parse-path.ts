/* eslint-disable max-lines -- one-pass SVG path scanner and geometry builder stay together on the hot path */
import type { Rect } from './primitives'
import type { VectorNetwork, VectorVertex, VectorSegment, VectorRegion, WindingRule } from './types'

interface SubPath {
  startVertexIndex: number
  segmentIndices: number[]
  closed: boolean
}

export type VectorPathWindingRule = WindingRule | 'NONE'

/** How far apart an end and its subpath's start can be from rounding alone. */
const CLOSING_ROUNDING = 1e-6
export type SVGPathParseResult = { ok: true; network: VectorNetwork } | { ok: false; error: string }

interface ParseOptions {
  includeOpenRegions: boolean
  strictCommands: boolean
}

/**
 * Parse an SVG path `d` attribute into a VectorNetwork.
 *
 * Reads every command SVG has in one pass, normalizing relative commands, smooth curves and arcs
 * to absolute M/L/C/Z (quadratics and arcs as cubics), as `svgpath` did through extra clones.
 *
 * Only closed subpaths form the fill region unless `includeOpenRegions` is set. SVG fills every
 * subpath as if it were closed, so set it for a filled path to keep holes that an open subpath and
 * a closed one cut together under the path's fill rule.
 */
export function parseSVGPath(
  d: string,
  windingRule: WindingRule = 'NONZERO',
  options: { includeOpenRegions?: boolean } = {}
): VectorNetwork {
  const parsed = parsePath(d, windingRule, {
    includeOpenRegions: options.includeOpenRegions ?? false,
    strictCommands: false
  })
  return parsed.ok ? parsed.network : { vertices: [], segments: [], regions: [] }
}

/**
 * Parse a `d` with any command SVG has, its closed subpaths filled under `windingRule` and, with
 * `includeOpenRegions`, its open ones too, as SVG fills them. Unlike `parseSVGPath`, a path that
 * does not parse says why.
 */
export function parseSVGPathData(
  d: string,
  windingRule: WindingRule,
  options: { includeOpenRegions: boolean }
): SVGPathParseResult {
  return parsePath(d, windingRule, { ...options, strictCommands: false })
}

/**
 * Parse one of a vector's paths as Figma writes them, `{ windingRule, data }` with `NONE` for an
 * open path, but with any command SVG has, as an author writes a path: relative commands, `H`, `V`,
 * and arcs read as the curves they draw.
 */
export function parseVectorPathData(
  d: string,
  windingRule: VectorPathWindingRule
): SVGPathParseResult {
  return parsePath(d, windingRule, {
    includeOpenRegions: windingRule !== 'NONE',
    strictCommands: false
  })
}

/** Parse the strict absolute command subset accepted by Figma's VectorPath API. */
export function parsePluginVectorPath(
  d: string,
  windingRule: VectorPathWindingRule
): SVGPathParseResult {
  return parsePath(d, windingRule, {
    includeOpenRegions: windingRule !== 'NONE',
    strictCommands: true
  })
}

const TAU = Math.PI * 2

/** How many parameters each lowercased command letter takes, or -1 when it is no command. */
function commandParamCount(lowerCode: number): number {
  switch (lowerCode) {
    case 0x61: // a
      return 7
    case 0x63: // c
      return 6
    case 0x68: // h
      return 1
    case 0x6c: // l
      return 2
    case 0x6d: // m
      return 2
    case 0x71: // q
      return 4
    case 0x72: // r
      return 4
    case 0x73: // s
      return 4
    case 0x74: // t
      return 2
    case 0x76: // v
      return 1
    case 0x7a: // z
      return 0
    default:
      return -1
  }
}

function isSpaceCode(ch: number): boolean {
  return (
    ch === 0x20 ||
    (ch >= 0x09 && ch <= 0x0d) ||
    ch === 0xa0 ||
    ch === 0x1680 ||
    ch === 0x180e ||
    (ch >= 0x2000 && ch <= 0x200a) ||
    ch === 0x2028 ||
    ch === 0x2029 ||
    ch === 0x202f ||
    ch === 0x205f ||
    ch === 0x3000 ||
    ch === 0xfeff
  )
}

function isDigitStartCode(ch: number): boolean {
  return (ch >= 0x30 && ch <= 0x39) || ch === 0x2b || ch === 0x2d || ch === 0x2e
}

function skipSpacesAt(text: string, index: number, max: number): number {
  while (index < max) {
    const ch = text.charCodeAt(index)
    if (ch === 0x20 || (ch >= 0x09 && ch <= 0x0d)) {
      index++
    } else if (ch >= 0xa0 && isSpaceCode(ch)) {
      index++
    } else {
      break
    }
  }
  return index
}

const POW10 = [
  1, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17,
  1e18, 1e19, 1e20, 1e21, 1e22
]

const MAX_SAFE = 9007199254740991

function unitVectorAngle(ux: number, uy: number, vx: number, vy: number): number {
  const sign = ux * vy - uy * vx < 0 ? -1 : 1
  let dot = ux * vx + uy * vy
  if (dot > 1) dot = 1
  if (dot < -1) dot = -1
  return sign * Math.acos(dot)
}

// eslint-disable-next-line complexity -- one pass normalizes every SVG command into absolute geometry
function parsePath(
  d: string,
  windingRule: VectorPathWindingRule,
  options: ParseOptions
): SVGPathParseResult {
  const vertices: VectorVertex[] = []
  const segments: VectorSegment[] = []
  const subPaths: SubPath[] = []
  // Open-addressed table of vertices by coordinate, so interning never builds a key string.
  // Values store the vertex index plus one: 0 is empty and -1 a tombstone.
  let hashCapacity = 64
  const hinted = Math.ceil(d.length / 24)
  while (hashCapacity < hinted && hashCapacity < 4096) hashCapacity <<= 1
  let hashMask = hashCapacity - 1
  let hashSize = 0
  let hashTombstones = 0
  let tableX = new Float64Array(hashCapacity)
  let tableY = new Float64Array(hashCapacity)
  let tableVal = new Int32Array(hashCapacity)
  const hashBits = new Float64Array(2)
  const hashWords = new Uint32Array(hashBits.buffer)
  let nanVertices: Map<string, number> | null = null

  let currentSubPath: SubPath | null = null
  // Geometry's current point and the vertex drawn there.
  let cx = 0
  let cy = 0
  let currentVertex = -1
  // The parser's current point, as svgpath's iterate tracked it (an arc ends on its target point
  // there, while geometry ends on its last cubic), and the subpath's start point.
  let px = 0
  let py = 0
  let contourX = 0
  let contourY = 0
  // The previous segment's kind after abs+unshort, for smooth C/S and Q/T reflection.
  let prevKind: 'C' | 'Q' | 'other' = 'other'
  let prevCubicX = 0
  let prevCubicY = 0
  let prevQuadX = 0
  let prevQuadY = 0

  let anySegment = false
  let firstRawCommand = 0
  let unsupportedCommand = 0
  let error = ''
  let strictUnsupported = false

  const max = d.length
  let index = 0

  function hashAt(x: number, y: number): number {
    hashBits[0] = x
    hashBits[1] = y
    let hash = hashWords[0] ^ Math.imul(hashWords[1], 0x9e3779b1)
    hash = Math.imul(hash ^ (hash >>> 16), 0x85ebca6b)
    hash = Math.imul(hash ^ (hash >>> 13), 0xc2b2ae35)
    return hash ^ (hash >>> 16)
  }

  function growTable(): void {
    const oldCapacity = hashCapacity
    const oldX = tableX
    const oldY = tableY
    const oldVal = tableVal
    hashCapacity = oldCapacity * 4
    hashMask = hashCapacity - 1
    tableX = new Float64Array(hashCapacity)
    tableY = new Float64Array(hashCapacity)
    tableVal = new Int32Array(hashCapacity)
    hashSize = 0
    hashTombstones = 0
    for (let i = 0; i < oldCapacity; i++) {
      const val = oldVal[i]
      if (val <= 0) continue
      const x = oldX[i]
      const y = oldY[i]
      let slot = hashAt(x, y) & hashMask
      while (tableVal[slot] !== 0) slot = (slot + 1) & hashMask
      tableX[slot] = x
      tableY[slot] = y
      tableVal[slot] = val
      hashSize++
    }
  }

  function getOrCreateVertex(x: number, y: number): number {
    if (x === 0) x = 0
    if (y === 0) y = 0
    // A string key merged all NaN coordinates into one vertex; keep that for the rare NaN input.
    if (Number.isNaN(x) || Number.isNaN(y)) {
      if (nanVertices === null) nanVertices = new Map()
      const key = `${x},${y}`
      const existing = nanVertices.get(key)
      if (existing !== undefined) return existing
      const idx = vertices.length
      vertices.push({ x, y })
      nanVertices.set(key, idx)
      return idx
    }
    if ((hashSize + hashTombstones + 1) * 2 > hashCapacity) growTable()
    let slot = hashAt(x, y) & hashMask
    let firstTombstone = -1
    for (;;) {
      const raw = tableVal[slot]
      if (raw === 0) {
        const idx = vertices.length
        vertices.push({ x, y })
        const target = firstTombstone >= 0 ? firstTombstone : slot
        tableX[target] = x
        tableY[target] = y
        tableVal[target] = idx + 1
        if (firstTombstone >= 0) hashTombstones--
        hashSize++
        return idx
      }
      if (raw === -1) {
        if (firstTombstone < 0) firstTombstone = slot
      } else if (tableX[slot] === x && tableY[slot] === y) {
        return raw - 1
      }
      slot = (slot + 1) & hashMask
    }
  }

  function removeVertex(x: number, y: number): void {
    if (x === 0) x = 0
    if (y === 0) y = 0
    if (Number.isNaN(x) || Number.isNaN(y)) {
      if (nanVertices !== null) nanVertices.delete(`${x},${y}`)
      return
    }
    let slot = hashAt(x, y) & hashMask
    for (;;) {
      const raw = tableVal[slot]
      if (raw === 0) return
      if (raw > 0 && tableX[slot] === x && tableY[slot] === y) {
        tableVal[slot] = -1
        hashSize--
        hashTombstones++
        return
      }
      slot = (slot + 1) & hashMask
    }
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
    const startIdx = currentVertex
    const endIdx = getOrCreateVertex(x2, y2)
    const segIdx = segments.length
    segments.push({
      start: startIdx,
      end: endIdx,
      tangentStart: { x: tx1 - x1, y: ty1 - y1 },
      tangentEnd: { x: tx2 - x2, y: ty2 - y2 }
    })
    if (currentSubPath) {
      currentSubPath.segmentIndices.push(segIdx)
    }
    currentVertex = endIdx
  }

  function addLine(x1: number, y1: number, x2: number, y2: number): void {
    addSegment(x1, y1, x2, y2, x1, y1, x2, y2)
  }

  /** A quadratic curve as a cubic, with `qx`/`qy` its control point, ending at `x`/`y`. */
  function addQuadratic(qx: number, qy: number, x: number, y: number): void {
    const cp1x = cx + (2 / 3) * (qx - cx)
    const cp1y = cy + (2 / 3) * (qy - cy)
    const cp2x = x + (2 / 3) * (qx - x)
    const cp2y = y + (2 / 3) * (qy - y)
    addSegment(cx, cy, x, y, cp1x, cp1y, cp2x, cp2y)
    cx = x
    cy = y
    px = x
    py = y
    prevQuadX = qx
    prevQuadY = qy
  }

  /**
   * A subpath that ends a hair off its start, as an arc turned into curves does, ends on the start
   * vertex, as Figma merges them; the point it ended on goes when no other segment uses it.
   */
  function closeOnStart(subPath: SubPath): void {
    const lastIndex = subPath.segmentIndices.at(-1)
    if (lastIndex === undefined) return
    const last = segments[lastIndex]
    if (last.end === subPath.startVertexIndex) return
    const stray = last.end
    last.end = subPath.startVertexIndex
    // Only the newest vertex can go without renumbering the others.
    if (stray !== vertices.length - 1) return
    let strayUses = 0
    for (const seg of segments) {
      if (seg.start === stray) strayUses++
      if (seg.end === stray) strayUses++
    }
    if (strayUses > 0) return
    const point = vertices[stray]
    vertices.pop()
    removeVertex(point.x, point.y)
  }

  /** One parsed segment has been fully read; record whether strict mode allows its command. */
  function recordCommand(effectiveCode: number): void {
    if (options.strictCommands && !strictUnsupported) {
      if (
        effectiveCode !== 0x4d &&
        effectiveCode !== 0x4c &&
        effectiveCode !== 0x51 &&
        effectiveCode !== 0x43 &&
        effectiveCode !== 0x5a
      ) {
        unsupportedCommand = effectiveCode
        strictUnsupported = true
      }
    }
  }

  function emitArc(
    x1: number,
    y1: number,
    x2: number,
    y2: number,
    fa: number,
    fs: number,
    rawRx: number,
    rawRy: number,
    phi: number
  ): void {
    const sinPhi = Math.sin((phi * TAU) / 360)
    const cosPhi = Math.cos((phi * TAU) / 360)
    const x1p = (cosPhi * (x1 - x2)) / 2 + (sinPhi * (y1 - y2)) / 2
    const y1p = (-sinPhi * (x1 - x2)) / 2 + (cosPhi * (y1 - y2)) / 2
    if ((x1p === 0 && y1p === 0) || rawRx === 0 || rawRy === 0) {
      addLine(cx, cy, x2, y2)
      cx = x2
      cy = y2
      return
    }
    let rx = Math.abs(rawRx)
    let ry = Math.abs(rawRy)
    const lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
    if (lambda > 1) {
      const scale = Math.sqrt(lambda)
      rx *= scale
      ry *= scale
    }
    const rxSq = rx * rx
    const rySq = ry * ry
    const x1pSq = x1p * x1p
    const y1pSq = y1p * y1p
    let radicant = rxSq * rySq - rxSq * y1pSq - rySq * x1pSq
    if (radicant < 0) radicant = 0
    radicant /= rxSq * y1pSq + rySq * x1pSq
    radicant = Math.sqrt(radicant) * (fa === fs ? -1 : 1)
    const cxp = ((radicant * rx) / ry) * y1p
    const cyp = ((radicant * -ry) / rx) * x1p
    const arcCx = cosPhi * cxp - sinPhi * cyp + (x1 + x2) / 2
    const arcCy = sinPhi * cxp + cosPhi * cyp + (y1 + y2) / 2
    const v1x = (x1p - cxp) / rx
    const v1y = (y1p - cyp) / ry
    const v2x = (-x1p - cxp) / rx
    const v2y = (-y1p - cyp) / ry
    let theta1 = unitVectorAngle(1, 0, v1x, v1y)
    let deltaTheta = unitVectorAngle(v1x, v1y, v2x, v2y)
    if (fs === 0 && deltaTheta > 0) deltaTheta -= TAU
    if (fs === 1 && deltaTheta < 0) deltaTheta += TAU
    const arcSegments = Math.max(Math.ceil(Math.abs(deltaTheta) / (TAU / 4)), 1)
    deltaTheta /= arcSegments
    let gx = cx
    let gy = cy
    for (let i = 0; i < arcSegments; i++) {
      const alpha = (4 / 3) * Math.tan(deltaTheta / 4)
      const ux1 = Math.cos(theta1)
      const uy1 = Math.sin(theta1)
      const ux2 = Math.cos(theta1 + deltaTheta)
      const uy2 = Math.sin(theta1 + deltaTheta)
      const p1x0 = ux1 - uy1 * alpha
      const p1y0 = uy1 + ux1 * alpha
      const p2x0 = ux2 + uy2 * alpha
      const p2y0 = uy2 - ux2 * alpha
      let tx = p1x0 * rx
      let ty = p1y0 * ry
      const cp1x = cosPhi * tx - sinPhi * ty + arcCx
      const cp1y = sinPhi * tx + cosPhi * ty + arcCy
      tx = p2x0 * rx
      ty = p2y0 * ry
      const cp2x = cosPhi * tx - sinPhi * ty + arcCx
      const cp2y = sinPhi * tx + cosPhi * ty + arcCy
      tx = ux2 * rx
      ty = uy2 * ry
      const endX = cosPhi * tx - sinPhi * ty + arcCx
      const endY = sinPhi * tx + cosPhi * ty + arcCy
      addSegment(gx, gy, endX, endY, cp1x, cp1y, cp2x, cp2y)
      gx = endX
      gy = endY
      theta1 += deltaTheta
    }
    cx = gx
    cy = gy
  }

  function scanFlag(): number {
    const ch = d.charCodeAt(index)
    if (ch === 0x30) {
      index++
      return 0
    }
    if (ch === 0x31) {
      index++
      return 1
    }
    error = `SvgPath: arc flag can be 0 or 1 only (at pos ${index})`
    return 0
  }

  // eslint-disable-next-line complexity -- one scanner keeps every svgpath number rule in one place
  function scanNumber(): number {
    const start = index
    if (index >= max) {
      error = `SvgPath: missed param (at pos ${index})`
      return 0
    }
    let ch = d.charCodeAt(index)
    let negative = false
    if (ch === 0x2b || ch === 0x2d) {
      negative = ch === 0x2d
      index++
      ch = index < max ? d.charCodeAt(index) : 0
    }
    if (!(ch >= 0x30 && ch <= 0x39) && ch !== 0x2e) {
      error = 'SvgPath: param should start with 0..9 or `.` (at pos ' + index + ')'
      return 0
    }
    let value = 0
    let fracDigits = 0
    let hasCeiling = false
    let hasDecimal = false
    let hasDot = false
    let hasDigits = false
    if (ch !== 0x2e) {
      const zeroFirst = ch === 0x30
      hasDigits = true
      if (zeroFirst) {
        if (index + 1 < max) {
          const next = d.charCodeAt(index + 1)
          if (next && next >= 0x30 && next <= 0x39) {
            error = `SvgPath: numbers started with \`0\` such as \`09\` are illegal (at pos ${start})`
            return 0
          }
        }
        index++
      } else {
        value = ch - 0x30
        index++
        let digits = 1
        while (index < max) {
          ch = d.charCodeAt(index)
          if (ch < 0x30 || ch > 0x39) break
          value = value * 10 + (ch - 0x30)
          digits++
          index++
        }
        hasCeiling = digits > 1
      }
      ch = index < max ? d.charCodeAt(index) : 0
    }
    if (ch === 0x2e) {
      hasDot = true
      index++
      ch = index < max ? d.charCodeAt(index) : 0
      while (ch >= 0x30 && ch <= 0x39) {
        value = value * 10 + (ch - 0x30)
        hasDigits = true
        hasDecimal = true
        fracDigits++
        index++
        ch = index < max ? d.charCodeAt(index) : 0
      }
    }
    if (ch === 0x65 || ch === 0x45) {
      if (hasDot && !hasCeiling && !hasDecimal) {
        error = `SvgPath: invalid float exponent (at pos ${index})`
        return 0
      }
      index++
      ch = index < max ? d.charCodeAt(index) : 0
      if (ch === 0x2b || ch === 0x2d) {
        index++
        ch = index < max ? d.charCodeAt(index) : 0
      }
      if (ch >= 0x30 && ch <= 0x39) {
        while (index < max && d.charCodeAt(index) >= 0x30 && d.charCodeAt(index) <= 0x39) index++
      } else {
        error = `SvgPath: invalid float exponent (at pos ${index})`
        return 0
      }
      return Number(d.slice(start, index)) + 0
    }
    if (!hasDigits) return Number(d.slice(start, index)) + 0
    if (!hasDot) {
      if (value > MAX_SAFE) return Number(d.slice(start, index)) + 0
      return (negative ? -value : value) + 0
    }
    if (value <= MAX_SAFE && fracDigits <= 22) {
      const result = value / POW10[fracDigits]
      return (negative ? -result : result) + 0
    }
    return Number(d.slice(start, index)) + 0
  }

  const params = new Float64Array(7)

  index = skipSpacesAt(d, index, max)
  while (index < max && !error) {
    const rawCommandCode = d.charCodeAt(index)
    const commandCode = rawCommandCode | 0x20
    const paramCount = commandParamCount(commandCode)
    if (paramCount < 0) {
      error = `SvgPath: bad command ${d[index]} (at pos ${index})`
      break
    }
    const commandLower = rawCommandCode >= 0x61
    const isArc = commandCode === 0x61
    index++
    index = skipSpacesAt(d, index, max)

    if (paramCount === 0) {
      if (!anySegment) {
        anySegment = true
        firstRawCommand = rawCommandCode
      }
      recordCommand(rawCommandCode)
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
        currentVertex = currentSubPath.startVertexIndex
      }
      px = contourX
      py = contourY
      prevKind = 'other'
      continue
    }

    let commaFound = false
    let groupIndex = 0
    let lastRX = 0
    let lastRY = 0
    const basePX = px
    const basePY = py
    for (;;) {
      for (let i = paramCount; i > 0; i--) {
        let value: number
        let ch: number
        if (isArc && (i === 3 || i === 4)) {
          value = scanFlag()
          if (error) break
          ch = index < max ? d.charCodeAt(index) : 0
        } else {
          const numberStart = index
          ch = index < max ? d.charCodeAt(index) : 0
          if (ch >= 0x31 && ch <= 0x39) {
            let whole = ch - 0x30
            index++
            let digits = 1
            while (index < max) {
              ch = d.charCodeAt(index)
              if (ch < 0x30 || ch > 0x39) break
              whole = whole * 10 + (ch - 0x30)
              digits++
              index++
            }
            if (digits <= 15 && ch !== 0x2e && ch !== 0x65 && ch !== 0x45) {
              value = whole + 0
            } else {
              index = numberStart
              value = scanNumber()
              if (error) break
              ch = index < max ? d.charCodeAt(index) : 0
            }
          } else {
            value = scanNumber()
            if (error) break
            ch = index < max ? d.charCodeAt(index) : 0
          }
        }
        params[paramCount - i] = value
        while (ch === 0x20 || (ch >= 0x09 && ch <= 0x0d) || (ch >= 0xa0 && isSpaceCode(ch))) {
          index++
          ch = index < max ? d.charCodeAt(index) : 0
        }
        commaFound = false
        if (ch === 0x2c) {
          index++
          ch = index < max ? d.charCodeAt(index) : 0
          while (ch === 0x20 || (ch >= 0x09 && ch <= 0x0d) || (ch >= 0xa0 && isSpaceCode(ch))) {
            index++
            ch = index < max ? d.charCodeAt(index) : 0
          }
          commaFound = true
        }
      }
      if (error) break
      // A command's later coordinate groups reuse its letter; after M/m they are L/l.
      let effective = rawCommandCode
      const isFirstSegment = !anySegment
      if (commandCode === 0x6d) {
        if (groupIndex > 0) effective = commandLower ? 0x6c : 0x4c
        else if (isFirstSegment) effective = 0x4d
      }
      if (commandCode === 0x72) {
        // `r` is accepted by svgpath as a command but never drawn; keep its endpoint tracking.
        if (groupIndex === 0) {
          if (!anySegment) {
            anySegment = true
            firstRawCommand = rawCommandCode
          }
          recordCommand(effective)
        }
        lastRX = params[2]
        lastRY = params[3]
        prevKind = 'other'
        groupIndex++
        if (commaFound) continue
        if (index >= max) break
        if (!isDigitStartCode(d.charCodeAt(index))) break
        continue
      }
      if (!anySegment) {
        anySegment = true
        firstRawCommand = rawCommandCode
      }
      recordCommand(effective)
      const lowerEffective = effective >= 0x61
      const code = lowerEffective ? effective - 0x20 : effective
      if (code === 0x4d) {
        const x = lowerEffective ? basePX + params[0] : params[0]
        const y = lowerEffective ? basePY + params[1] : params[1]
        cx = x
        cy = y
        px = x
        py = y
        contourX = x
        contourY = y
        const startVertexIndex = getOrCreateVertex(x, y)
        currentVertex = startVertexIndex
        currentSubPath = { startVertexIndex, segmentIndices: [], closed: false }
        subPaths.push(currentSubPath)
        prevKind = 'other'
      } else if (code === 0x4c) {
        const x = lowerEffective ? px + params[0] : params[0]
        const y = lowerEffective ? py + params[1] : params[1]
        addLine(cx, cy, x, y)
        cx = x
        cy = y
        px = x
        py = y
        prevKind = 'other'
      } else if (code === 0x48) {
        const x = lowerEffective ? px + params[0] : params[0]
        addLine(cx, cy, x, cy)
        cx = x
        px = x
        prevKind = 'other'
      } else if (code === 0x56) {
        const y = lowerEffective ? py + params[0] : params[0]
        addLine(cx, cy, cx, y)
        cy = y
        py = y
        prevKind = 'other'
      } else if (code === 0x43) {
        const cp1x = lowerEffective ? px + params[0] : params[0]
        const cp1y = lowerEffective ? py + params[1] : params[1]
        const cp2x = lowerEffective ? px + params[2] : params[2]
        const cp2y = lowerEffective ? py + params[3] : params[3]
        const x = lowerEffective ? px + params[4] : params[4]
        const y = lowerEffective ? py + params[5] : params[5]
        const startIdx = currentVertex
        const endIdx = getOrCreateVertex(x, y)
        const segIdx = segments.length
        segments.push({
          start: startIdx,
          end: endIdx,
          tangentStart: { x: cp1x - cx, y: cp1y - cy },
          tangentEnd: { x: cp2x - x, y: cp2y - y }
        })
        if (currentSubPath) currentSubPath.segmentIndices.push(segIdx)
        currentVertex = endIdx
        cx = x
        cy = y
        px = x
        py = y
        prevKind = 'C'
        prevCubicX = cp2x
        prevCubicY = cp2y
      } else if (code === 0x53) {
        const cp2x = lowerEffective ? px + params[0] : params[0]
        const cp2y = lowerEffective ? py + params[1] : params[1]
        const x = lowerEffective ? px + params[2] : params[2]
        const y = lowerEffective ? py + params[3] : params[3]
        const cp1x = prevKind === 'C' ? -(prevCubicX - px) + px : px
        const cp1y = prevKind === 'C' ? -(prevCubicY - py) + py : py
        addSegment(cx, cy, x, y, cp1x, cp1y, cp2x, cp2y)
        cx = x
        cy = y
        px = x
        py = y
        prevKind = 'C'
        prevCubicX = cp2x
        prevCubicY = cp2y
      } else if (code === 0x51) {
        const qx = lowerEffective ? px + params[0] : params[0]
        const qy = lowerEffective ? py + params[1] : params[1]
        const x = lowerEffective ? px + params[2] : params[2]
        const y = lowerEffective ? py + params[3] : params[3]
        addQuadratic(qx, qy, x, y)
        prevKind = 'Q'
      } else if (code === 0x54) {
        const x = lowerEffective ? px + params[0] : params[0]
        const y = lowerEffective ? py + params[1] : params[1]
        const qx = prevKind === 'Q' ? -(prevQuadX - px) + px : px
        const qy = prevKind === 'Q' ? -(prevQuadY - py) + py : py
        addQuadratic(qx, qy, x, y)
        prevKind = 'Q'
      } else if (code === 0x41) {
        const x = lowerEffective ? px + params[5] : params[5]
        const y = lowerEffective ? py + params[6] : params[6]
        emitArc(px, py, x, y, params[3], params[4], params[0], params[1], params[2])
        px = x
        py = y
        prevKind = 'other'
      }
      groupIndex++
      if (commaFound) continue
      if (index >= max) break
      if (!isDigitStartCode(d.charCodeAt(index))) break
    }
    if (!error && commandCode === 0x72) {
      if (commandLower) {
        px = basePX + lastRX
        py = basePY + lastRY
      } else {
        px = lastRX
        py = lastRY
      }
    }
  }
  // Path errors and the leading-command check follow svgpath's ordering.
  if (anySegment && firstRawCommand !== 0x4d && firstRawCommand !== 0x6d) {
    return { ok: false, error: 'SvgPath: string should start with `M` or `m`' }
  }
  if (error) return { ok: false, error }
  if (options.strictCommands && unsupportedCommand !== 0) {
    return {
      ok: false,
      error: `Unsupported path command ${String.fromCharCode(unsupportedCommand)}`
    }
  }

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

  return { ok: true, network: { vertices, segments, regions } }
}

/** A `viewBox` value as a rect, or null when it is malformed or does not establish a viewport. */
export function parseSVGViewBoxValue(value: string | null | undefined): Rect | null {
  if (!value) return null
  const values = value
    .trim()
    .split(/[\s,]+/)
    .map(Number)
  if (values.length !== 4 || values.some((entry) => !Number.isFinite(entry))) return null
  const [x = 0, y = 0, width = 0, height = 0] = values
  if (width <= 0 || height <= 0) return null
  return { x, y, width, height }
}
