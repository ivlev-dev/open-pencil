export * from './vectorize'
export * from './handle-selection'
export { freehandNetwork, simplifyFreehand } from './freehand'

export {
  breakAtVertex,
  deleteVectorParts,
  deleteVertex,
  findAllHandles,
  findOppositeHandle,
  mirrorHandle,
  nearestPointOnNetwork,
  removeVertex,
  splitSegmentAt
} from './bezier'

import type { CanvasKit, Path } from '@open-pencil/canvaskit'
import type { VectorNetwork, VectorRegion, WindingRule } from '@open-pencil/scene-graph'
import { GeometryCommand, readGeometryBlob } from '@open-pencil/scene-graph/geometry'
import {
  addOpenSegmentsToPath,
  addRegionToPath,
  type PathSink
} from '@open-pencil/scene-graph/paths'
export { bendClickHandles, type BendClick, type BendClickHandle } from './bend-click'
export { vectorNetworkToCenterlinePath, fitCircleArc, isClosedThinCrescent } from './centerline'
export { regenerateFillGeometry } from './fill-geometry'
export { regionAtPoint, regionHatchPeriod, regionVertexIndices } from './regions/hit'
export { vectorChangesFromPagePath, type VectorPathChanges } from './placement'

/**
 * Fill types go on the detached `Path`: CanvasKit 0.41's `PathBuilder.setFillType` returns an
 * undeleted copy of the builder, which leaks about 860 bytes per call.
 */
function fillType(ck: CanvasKit, windingRule: WindingRule) {
  return windingRule === 'EVENODD' ? ck.FillType.EvenOdd : ck.FillType.Winding
}

/**
 * Path commands recorded in flat arrays and built into one native path, rather than through a
 * PathBuilder call per segment, whose wasm boundary cost dominates long networks.
 */
class BatchedPathSink implements PathSink {
  private verbs: Uint8Array
  private points: Float32Array
  private verbCount = 0
  private pointCount = 0

  constructor(
    private readonly ck: CanvasKit,
    verbCapacity = 64,
    pointCapacity = 128
  ) {
    this.verbs = new Uint8Array(Math.max(64, verbCapacity))
    this.points = new Float32Array(Math.max(128, pointCapacity))
  }

  moveTo(x: number, y: number): void {
    this.pushVerb(this.ck.MOVE_VERB)
    this.reserve(2)
    this.points[this.pointCount++] = x
    this.points[this.pointCount++] = y
  }

  lineTo(x: number, y: number): void {
    this.pushVerb(this.ck.LINE_VERB)
    this.reserve(2)
    this.points[this.pointCount++] = x
    this.points[this.pointCount++] = y
  }

  quadTo(x1: number, y1: number, x: number, y: number): void {
    this.pushVerb(this.ck.QUAD_VERB)
    this.reserve(4)
    this.points[this.pointCount++] = x1
    this.points[this.pointCount++] = y1
    this.points[this.pointCount++] = x
    this.points[this.pointCount++] = y
  }

  cubicTo(x1: number, y1: number, x2: number, y2: number, x: number, y: number): void {
    this.pushVerb(this.ck.CUBIC_VERB)
    this.reserve(6)
    this.points[this.pointCount++] = x1
    this.points[this.pointCount++] = y1
    this.points[this.pointCount++] = x2
    this.points[this.pointCount++] = y2
    this.points[this.pointCount++] = x
    this.points[this.pointCount++] = y
  }

  close(): void {
    this.pushVerb(this.ck.CLOSE_VERB)
  }

  toPath(winding?: WindingRule): Path {
    const path = this.ck.Path.MakeFromVerbsPointsWeights(
      this.verbs.subarray(0, this.verbCount),
      this.points.subarray(0, this.pointCount)
    )
    if (winding) path.setFillType(fillType(this.ck, winding))
    return path
  }

  private pushVerb(verb: number): void {
    if (this.verbCount === this.verbs.length) {
      const grown = new Uint8Array(this.verbs.length * 2)
      grown.set(this.verbs)
      this.verbs = grown
    }
    this.verbs[this.verbCount++] = verb
  }

  private reserve(count: number): void {
    if (this.pointCount + count <= this.points.length) return
    let capacity = this.points.length * 2
    while (capacity < this.pointCount + count) capacity *= 2
    const grown = new Float32Array(capacity)
    grown.set(this.points.subarray(0, this.pointCount))
    this.points = grown
  }
}

interface PathCommands extends PathSink {
  quadTo(x1: number, y1: number, x: number, y: number): void
  toPath(winding?: WindingRule): Path
}

/** A sink that builds the path into CanvasKit; falls back to PathBuilder where batching is absent. */
function pathCommands(ck: CanvasKit, verbHint = 0, pointHint = 0): PathCommands {
  // Some callers pass a minimal stand-in with only PathBuilder and FillType, as tests do.
  const candidate: {
    Path?: { MakeFromVerbsPointsWeights?: unknown }
    MOVE_VERB?: unknown
  } = ck
  if (
    typeof candidate.Path?.MakeFromVerbsPointsWeights === 'function' &&
    candidate.MOVE_VERB !== undefined
  ) {
    return new BatchedPathSink(ck, verbHint, pointHint)
  }
  const builder = new ck.PathBuilder()
  return {
    moveTo: (x, y) => {
      builder.moveTo(x, y)
    },
    lineTo: (x, y) => {
      builder.lineTo(x, y)
    },
    quadTo: (x1, y1, x, y) => {
      builder.quadTo(x1, y1, x, y)
    },
    cubicTo: (x1, y1, x2, y2, x, y) => {
      builder.cubicTo(x1, y1, x2, y2, x, y)
    },
    close: () => {
      builder.close()
    },
    toPath: (winding) => {
      const path = builder.detachAndDelete()
      if (winding) path.setFillType(fillType(ck, winding))
      return path
    }
  }
}

/** One region of `network` as a path with the region's fill rule. */
export function regionPath(
  ck: CanvasKit,
  network: Pick<VectorNetwork, 'vertices' | 'segments'>,
  region: Pick<VectorRegion, 'loops' | 'windingRule'>
): Path {
  let segmentCount = 0
  for (const loop of region.loops) segmentCount += loop.length
  const commands = pathCommands(ck, segmentCount * 2 + 4, segmentCount * 8 + 8)
  addRegionToPath(commands, region, network.segments, network.vertices)
  return commands.toPath(region.windingRule)
}

/** A vector network's paths; `cornerRadius` rounds open corners that set no radius of their own. */
export function vectorNetworkToPath(
  ck: CanvasKit,
  network: VectorNetwork,
  cornerRadius = 0
): Path[] {
  const { vertices, segments, regions } = network

  if (regions.length > 0) {
    const paths: Path[] = []
    const inRegion = new Uint8Array(segments.length)
    let openCount = segments.length
    for (const region of regions) {
      for (const loop of region.loops) {
        for (const index of loop) {
          if (index < segments.length && inRegion[index] === 0) {
            inRegion[index] = 1
            openCount--
          }
        }
      }
      paths.push(regionPath(ck, network, region))
    }

    if (openCount > 0) {
      const openSegments = segments.filter((_, index) => inRegion[index] === 0)
      const commands = pathCommands(ck, openSegments.length * 2 + 4, openSegments.length * 8 + 8)
      addOpenSegmentsToPath(commands, openSegments, vertices, cornerRadius)
      paths.push(commands.toPath())
    }
    return paths
  }

  const commands = pathCommands(ck, segments.length * 2 + 4, segments.length * 8 + 8)
  addOpenSegmentsToPath(commands, segments, vertices, cornerRadius)
  return [commands.toPath()]
}

export function geometryBlobToPath(
  ck: CanvasKit,
  blob: Uint8Array,
  windingRule: WindingRule
): Path {
  if (!(blob.buffer instanceof ArrayBuffer)) return new ck.PathBuilder().detachAndDelete()
  const commands = pathCommands(ck)
  readGeometryBlob(blob, (command, c) => {
    if (command === GeometryCommand.CLOSE) commands.close()
    else if (command === GeometryCommand.MOVE) commands.moveTo(c[0], c[1])
    else if (command === GeometryCommand.LINE) commands.lineTo(c[0], c[1])
    else if (command === GeometryCommand.QUAD) commands.quadTo(c[0], c[1], c[2], c[3])
    else commands.cubicTo(c[0], c[1], c[2], c[3], c[4], c[5])
  })
  return commands.toPath(windingRule)
}
export {
  isLineSegment,
  nearestPointOnCubic,
  segmentToAbsolute,
  splitCubicAt,
  type CubicPoints,
  type NearestResult,
  type NetworkNearestResult
} from './curve-math'
export { extractSubNetwork, findConnectedComponents } from './connectivity'
