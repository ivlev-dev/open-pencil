import { expect, test } from 'bun:test'

import { TileFrameBudget } from '#core/canvas/renderer/tiles/budget'

test('lowers the tile budget on a missed frame and grows it back while idle', () => {
  // frameTime is read once at the end of each adapted frame, in finish().
  const stamps = [
    5, // first frame: no previous interval to judge
    12, // a fast frame ten milliseconds after the first
    40, // 26 ms after that fast frame, continuing a frame that left tiles: a missed frame
    45 // a fast frame while idle returns some budget
  ]
  const budget = new TileFrameBudget({ adaptive: true, frameTime: () => stamps.shift() ?? 0 })
  expect(budget.current(false)).toBe(8)
  budget.finish(0, 8, false, 0, false)
  expect(budget.current(false)).toBe(8)

  budget.finish(10, 8, false, 0, true)
  expect(budget.current(false)).toBe(8)

  budget.finish(36, 8, false, 0, true)
  expect(budget.current(false)).toBe(6)

  budget.finish(44, 6, false, 0, true)
  expect(budget.current(false)).toBe(7)
})

test('a slow environment whose frames all pace slowly keeps the base budget', () => {
  let frame = 0
  const budget = new TileFrameBudget({ adaptive: true, frameTime: () => frame * 100 + 5 })
  for (let index = 0; index < 6; index++) {
    frame = index
    budget.finish(frame * 100, 8, false, 2, index > 0)
  }
  expect(budget.current(false)).toBe(8)
  expect(budget.current(true)).toBe(2)
})

test('shrinks only the kind of frame that overran, and keeps a fixed budget unadapted', () => {
  const movingTimes = [5, 12, 33]
  const moving = new TileFrameBudget({ adaptive: true, frameTime: () => movingTimes.shift() ?? 0 })
  moving.finish(0, 8, false, 0, false)
  moving.finish(10, 8, true, 0, true)
  expect(moving.current(true)).toBe(2)
  // A moving frame from 20 to 33 spans 13 ms with two jobs under an 8 ms budget.
  moving.finish(20, 8, true, 2, true)
  expect(moving.current(true)).toBe(1.7)
  expect(moving.current(false)).toBe(8)

  const idleTimes = [5, 12, 38]
  const idle = new TileFrameBudget({ adaptive: true, frameTime: () => idleTimes.shift() ?? 0 })
  idle.finish(0, 8, false, 0, false)
  idle.finish(10, 8, false, 0, true)
  idle.finish(20, 8, false, 2, true)
  expect(idle.current(false)).toBe(6.8)
  expect(idle.current(true)).toBe(2)

  const fixed = new TileFrameBudget({ adaptive: false, frameTime: () => 100 })
  fixed.finish(0, 8, false, 2, true)
  expect(fixed.current(false)).toBe(8)
  expect(fixed.current(true)).toBe(2)
})
