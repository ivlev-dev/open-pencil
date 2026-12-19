import { rendererNow } from '#core/canvas/renderer/clock'

const TILE_FRAME_BUDGET_MS = 8
/** Tile work per frame while the viewport moves, leaving the rest to input and presentation. */
const NAVIGATION_TILE_BUDGET_MS = 2
/** Bounds an adaptive idle budget shrinks to after missed frames and grows to while idle. */
const MIN_IDLE_TILE_BUDGET_MS = 2
const MAX_IDLE_TILE_BUDGET_MS = TILE_FRAME_BUDGET_MS
const MIN_NAVIGATION_TILE_BUDGET_MS = 1
/** Frame interval that counts as a missed frame, and the fastest interval still leaving slack. */
const MISSED_FRAME_MS = 24
const FAST_FRAME_MS = 18
/** Intervals below this are back-to-back renders of one display frame, not a frame cadence. */
const MIN_CADENCE_MS = 4
const BUDGET_OVERRUN_SLACK_MS = 4

/**
 * The tile work a frame may spend: fixed at eight milliseconds while resting and two while the
 * view moves, or adapted to how frames are actually pacing. A missed frame or a long tile frame
 * lowers the next budget; a fast idle frame returns slack to the background stages.
 */
export class TileFrameBudget {
  private idleMs = TILE_FRAME_BUDGET_MS
  private navigationMs = NAVIGATION_TILE_BUDGET_MS
  private lastFrameStartedAt: number | null = null
  /** Smoothed interval between consecutive continuous frames, to know this device's cadence. */
  private typicalIntervalMs: number | null = null
  private readonly adaptive: boolean
  private readonly frameTime: () => number

  constructor(options: { adaptive: boolean; frameTime?: () => number }) {
    this.adaptive = options.adaptive
    this.frameTime = options.frameTime ?? rendererNow
  }

  /** The budget for a frame of the given kind. */
  current(moving: boolean): number {
    return moving ? this.navigationMs : this.idleMs
  }

  /** Starts timing an adapted frame; zero for a fixed budget. */
  start(): number {
    return this.adaptive ? this.frameTime() : 0
  }

  /**
   * Adapts the budget once an adapted frame of `jobs` tile jobs ran for `budgetMs` from
   * `startedAt`. A frame missing its slot after a steady fast run, or one overrunning its
   * budget with several jobs in flight, lowers the budget; a fast idle frame raises it again. A
   * slow environment whose frames are all long is left on the fixed budget, as shrinking cannot
   * shorten the frame there.
   */
  finish(
    startedAt: number,
    budgetMs: number,
    moving: boolean,
    jobs: number,
    continued: boolean
  ): void {
    if (!this.adaptive) return
    const endedAt = this.frameTime()
    const renderMs = Math.max(0, endedAt - startedAt)
    const previousStart = this.lastFrameStartedAt
    this.lastFrameStartedAt = startedAt
    const intervalMs = previousStart === null ? 0 : Math.max(0, startedAt - previousStart)
    let typical = this.typicalIntervalMs
    let missed = false
    if (continued && previousStart !== null && intervalMs >= MIN_CADENCE_MS) {
      const threshold =
        typical === null ? Number.POSITIVE_INFINITY : Math.max(MISSED_FRAME_MS, typical * 1.5)
      missed = intervalMs > threshold
      if (!missed) typical = typical === null ? intervalMs : typical * 0.8 + intervalMs * 0.2
      this.typicalIntervalMs = typical
    }
    // A device that paces every frame slowly, such as a software rasterizer, has no healthy
    // cadence to protect: lowering the budget only spreads the same tiles over more frames.
    const healthyCadence = typical !== null && typical < MISSED_FRAME_MS
    const overran = healthyCadence && jobs > 1 && renderMs > budgetMs + BUDGET_OVERRUN_SLACK_MS
    if (missed || overran) {
      const shrink = missed ? 0.75 : 0.85
      if (moving) {
        this.navigationMs = Math.max(MIN_NAVIGATION_TILE_BUDGET_MS, this.navigationMs * shrink)
      } else {
        this.idleMs = Math.max(MIN_IDLE_TILE_BUDGET_MS, this.idleMs * shrink)
      }
      return
    }
    if (intervalMs <= 0 || intervalMs >= FAST_FRAME_MS || renderMs >= budgetMs) return
    if (moving) {
      this.navigationMs = Math.min(NAVIGATION_TILE_BUDGET_MS, this.navigationMs + 0.25)
      return
    }
    this.idleMs = Math.min(MAX_IDLE_TILE_BUDGET_MS, this.idleMs + 1)
  }
}

export { TILE_FRAME_BUDGET_MS, NAVIGATION_TILE_BUDGET_MS }
