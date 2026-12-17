/**
 * Deep equality for the plain values formats and layers hold: identical references match at once,
 * and arrays, typed arrays, and plain objects are walked without a generic walker's bookkeeping.
 * Objects with another prototype go to `compareOther`, which defaults to treating them as unequal.
 */
// eslint-disable-next-line complexity -- hot equality fast path
export function samePlainValue(
  left: unknown,
  right: unknown,
  compareOther?: (left: unknown, right: unknown) => boolean
): boolean {
  if (Object.is(left, right)) return true
  if (left === null || right === null || typeof left !== 'object' || typeof right !== 'object')
    return false
  const leftArray = Array.isArray(left)
  const rightArray = Array.isArray(right)
  if (leftArray || rightArray) {
    if (!leftArray || !rightArray || left.length !== right.length) return false
    for (let i = 0; i < left.length; i++)
      if (!samePlainValue(left[i], right[i], compareOther)) return false
    return true
  }
  if (ArrayBuffer.isView(left) || ArrayBuffer.isView(right)) {
    if (!ArrayBuffer.isView(left) || !ArrayBuffer.isView(right)) return false
    if (left.byteLength !== right.byteLength) return false
    const a = new Uint8Array(left.buffer, left.byteOffset, left.byteLength)
    const b = new Uint8Array(right.buffer, right.byteOffset, right.byteLength)
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
    return true
  }
  const leftPrototype: unknown = Object.getPrototypeOf(left)
  const rightPrototype: unknown = Object.getPrototypeOf(right)
  if (
    (leftPrototype !== Object.prototype && leftPrototype !== null) ||
    (rightPrototype !== Object.prototype && rightPrototype !== null)
  )
    return compareOther ? compareOther(left, right) : false
  let leftCount = 0
  for (const key in left) {
    if (!Object.hasOwn(left, key)) continue
    leftCount++
    if (!Object.hasOwn(right, key)) return false
    if (!samePlainValue(Reflect.get(left, key), Reflect.get(right, key), compareOther)) return false
  }
  let rightCount = 0
  for (const key in right) if (Object.hasOwn(right, key)) rightCount++
  return leftCount === rightCount
}
