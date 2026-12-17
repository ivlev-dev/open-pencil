import { expect, test } from 'bun:test'

import { samePlainValue } from '@open-pencil/std/equal'

test('samePlainValue compares primitives with Object.is', () => {
  expect(samePlainValue(1, 1)).toBe(true)
  expect(samePlainValue(Number.NaN, Number.NaN)).toBe(true)
  expect(samePlainValue(0, -0)).toBe(false)
  expect(samePlainValue('a', 'a')).toBe(true)
  expect(samePlainValue(null, null)).toBe(true)
  expect(samePlainValue(1, '1')).toBe(false)
})

test('samePlainValue walks arrays and plain objects', () => {
  expect(samePlainValue([1, { a: 2 }], [1, { a: 2 }])).toBe(true)
  expect(samePlainValue([1, 2], [1, 2, 3])).toBe(false)
  expect(samePlainValue({ a: 1, b: [2] }, { b: [2], a: 1 })).toBe(true)
  expect(samePlainValue({ a: 1 }, { a: 1, b: 2 })).toBe(false)
  expect(samePlainValue({ a: 1 }, [1])).toBe(false)
  expect(samePlainValue(Object.create(null) as object, {})).toBe(true)
})

test('samePlainValue compares typed arrays by bytes', () => {
  expect(samePlainValue(new Uint8Array([1, 2]), new Uint8Array([1, 2]))).toBe(true)
  expect(samePlainValue(new Uint8Array([1, 2]), new Uint8Array([1, 3]))).toBe(false)
  expect(samePlainValue(new Uint8Array([1]), new Uint16Array([1]))).toBe(false)
  expect(samePlainValue(new Uint8Array([1]), [1])).toBe(false)
})

test('samePlainValue sends other prototypes to the fallback', () => {
  expect(samePlainValue(new Date(1), new Date(1))).toBe(false)
  const compareDates = (left: unknown, right: unknown): boolean =>
    left instanceof Date && right instanceof Date && left.getTime() === right.getTime()
  expect(samePlainValue(new Date(1), new Date(1), compareDates)).toBe(true)
  expect(samePlainValue(new Date(1), new Date(2), compareDates)).toBe(false)
  expect(samePlainValue(new Date(1), {}, compareDates)).toBe(false)
})
