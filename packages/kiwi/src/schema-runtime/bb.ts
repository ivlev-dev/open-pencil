let int32 = new Int32Array(1)
let float32 = new Float32Array(int32.buffer)
const textDecoder = new TextDecoder()

export class ByteBuffer {
  private _data: Uint8Array
  private _index: number
  length: number

  constructor(data?: Uint8Array) {
    if (data && !(data instanceof Uint8Array)) {
      throw new Error('Must initialize a ByteBuffer with a Uint8Array')
    }
    this._data = data || new Uint8Array(256)
    this._index = 0
    this.length = data ? data.length : 0
  }

  get offset(): number {
    return this._index
  }

  set offset(value: number) {
    this._index = value
  }

  /** The bytes this buffer reads, as a view rather than a copy. */
  get bytes(): Uint8Array {
    return this._data
  }

  /**
   * Returns a view into the internal buffer, not a copy.
   *
   * Consumers transferring this Uint8Array across thread boundaries (e.g. via
   * postMessage with transferables) MUST copy first: `new Uint8Array(buffer)`.
   * Otherwise, if multiple Uint8Arrays share the same underlying ArrayBuffer and
   * one is transferred, all views into that buffer become detached.
   */
  toUint8Array(): Uint8Array {
    return this._data.subarray(0, this.length)
  }

  readByte(): number {
    return this._data[this._index++]
  }

  readByteArray(): Uint8Array {
    const length = this.readVarUint()
    const start = this._index
    this._index = start + length
    return this._data.slice(start, start + length)
  }

  skipByteArray(): void {
    const length = this.readVarUint()
    this._index += length
  }

  readVarFloat(): number {
    const index = this._index
    const data = this._data
    const first = data[index]
    if (first === 0) {
      this._index = index + 1
      return 0
    }

    let bits = first | (data[index + 1] << 8) | (data[index + 2] << 16) | (data[index + 3] << 24)
    this._index = index + 4
    bits = (bits << 23) | (bits >>> 9)
    int32[0] = bits
    return float32[0]
  }

  readVarUint(): number {
    const data = this._data
    let i = this._index
    let b = data[i++]
    let value = b & 127
    if (b < 128) {
      this._index = i
      return value
    }
    b = data[i++]
    value |= (b & 127) << 7
    if (b < 128) {
      this._index = i
      return value
    }
    b = data[i++]
    value |= (b & 127) << 14
    if (b < 128) {
      this._index = i
      return value
    }
    b = data[i++]
    value |= (b & 127) << 21
    if (b < 128) {
      this._index = i
      return value
    }
    b = data[i++]
    value |= (b & 127) << 28
    this._index = i
    return value >>> 0
  }

  readVarInt(): number {
    let value = this.readVarUint() | 0
    return value & 1 ? ~(value >>> 1) : value >>> 1
  }

  readVarUint64(): bigint {
    let value = BigInt(0)
    let shift = BigInt(0)
    let seven = BigInt(7)
    let byte = this.readByte()
    while (byte & 128 && shift < 56) {
      value |= BigInt(byte & 127) << shift
      shift += seven
      byte = this.readByte()
    }
    value |= BigInt(byte) << shift
    return value
  }

  readVarInt64(): bigint {
    let value = this.readVarUint64()
    let one = BigInt(1)
    let sign = value & one
    value >>= one
    return sign ? ~value : value
  }

  readString(): string {
    const data = this._data
    const start = this._index
    let i = start
    let ascii = true
    while (i < data.length) {
      const byte = data[i]
      if (byte === 0) {
        this._index = i + 1
        if (!ascii) return textDecoder.decode(data.subarray(start, i))
        let result = ''
        for (let j = start; j < i; j++) result += String.fromCharCode(data[j])
        return result
      }
      if (byte >= 0x80) ascii = false
      i++
    }
    throw new Error('Unterminated string in Kiwi message')
  }

  skipString(): void {
    this._index = this.findStringTerminator(this._index) + 1
  }

  /** Skips a varuint's bytes without materializing the value. */
  skipVarUint(): void {
    const data = this._data
    let i = this._index
    if (data[i++] < 128) {
      this._index = i
      return
    }
    if (data[i++] < 128) {
      this._index = i
      return
    }
    if (data[i++] < 128) {
      this._index = i
      return
    }
    if (data[i++] < 128) {
      this._index = i
      return
    }
    this._index = i + 1
  }

  /** Skips a varfloat's bytes: zero and denormals take one byte, others four. */
  skipVarFloat(): void {
    const index = this._index
    this._index = index + (this._data[index] === 0 ? 1 : 4)
  }

  /** Skips a varuint64/varint64 encoded value. */
  skipVarUint64(): void {
    const data = this._data
    let i = this._index
    let byte = data[i++]
    let shift = 0
    while (byte & 128 && shift < 56) {
      shift += 7
      byte = data[i++]
    }
    this._index = i
  }

  skipBytes(count: number): void {
    this._index += count
  }

  skipVarUints(count: number): void {
    const data = this._data
    let i = this._index
    for (let n = 0; n < count; n++) while (data[i++] & 128) {}
    this._index = i
  }

  skipVarFloats(count: number): void {
    const data = this._data
    let i = this._index
    for (let n = 0; n < count; n++) i += data[i] === 0 ? 1 : 4
    this._index = i
  }

  skipStrings(count: number): void {
    const data = this._data
    let i = this._index
    for (let n = 0; n < count; n++) {
      const end = data.indexOf(0, i)
      if (end === -1) throw new Error('Unterminated string in Kiwi message')
      i = end + 1
    }
    this._index = i
  }

  skipVarUint64s(count: number): void {
    const data = this._data
    let i = this._index
    for (let n = 0; n < count; n++) {
      let byte = data[i++]
      let shift = 0
      while (byte & 128 && shift < 56) {
        shift += 7
        byte = data[i++]
      }
    }
    this._index = i
  }

  private findStringTerminator(start: number): number {
    const index = this._data.indexOf(0, start)
    if (index === -1) throw new Error('Unterminated string in Kiwi message')
    return index
  }

  /** Ensures room for `amount` more bytes without advancing the length. */
  private _capacity(needed: number): void {
    if (needed <= this._data.length) return
    let capacity = this._data.length * 2 || 256
    while (capacity < needed) capacity *= 2
    const data = new Uint8Array(capacity)
    data.set(this._data)
    this._data = data
  }

  private _growBy(amount: number): number {
    const index = this.length
    this._capacity(index + amount)
    this.length = index + amount
    return index
  }

  writeByte(value: number): void {
    this._data[this._growBy(1)] = value
  }

  writeByteArray(value: Uint8Array): void {
    if (!(value instanceof Uint8Array) && !Array.isArray(value)) {
      throw new TypeError('Expected byte array')
    }
    this.writeVarUint(value.length)
    const index = this._growBy(value.length)
    this._data.set(value, index)
  }

  writeVarFloat(value: number): void {
    // Reinterpret as an integer
    float32[0] = value
    let bits = int32[0]

    // Move the exponent to the first 8 bits
    bits = (bits >>> 23) | (bits << 9)

    // Optimization: use a single byte to store zero and denormals (check for an exponent of 0)
    if ((bits & 255) === 0) {
      this._data[this._growBy(1)] = 0
      return
    }

    // Endian-independent 32-bit write
    const index = this._growBy(4)
    const data = this._data
    data[index] = bits
    data[index + 1] = bits >> 8
    data[index + 2] = bits >> 16
    data[index + 3] = bits >> 24
  }

  writeVarUint(value: number): void {
    if (value < 0 || value > 0xffff_ffff) throw new Error('Outside uint range: ' + value)
    const index = this.length
    this._capacity(index + 5)
    const data = this._data
    let i = index
    do {
      const byte = value & 127
      value >>>= 7
      data[i++] = value ? byte | 128 : byte
    } while (value)
    this.length = i
  }

  writeVarInt(value: number): void {
    if (value < -0x8000_0000 || value > 0x7fff_ffff) throw new Error('Outside int range: ' + value)
    this.writeVarUint(((value << 1) ^ (value >> 31)) >>> 0)
  }

  writeVarUint64(value: bigint | string): void {
    if (typeof value === 'string') value = BigInt(value)
    else if (typeof value !== 'bigint')
      throw new Error(`Expected bigint but got ${typeof value}: ${String(value)}`)
    if (value < 0 || value > BigInt('0xFFFFFFFFFFFFFFFF'))
      throw new Error('Outside uint64 range: ' + value)
    let mask = BigInt(127)
    let seven = BigInt(7)
    for (let i = 0; value > mask && i < 8; i++) {
      this.writeByte(Number(value & mask) | 128)
      value >>= seven
    }
    this.writeByte(Number(value))
  }

  writeVarInt64(value: bigint | string): void {
    if (typeof value === 'string') value = BigInt(value)
    else if (typeof value !== 'bigint')
      throw new Error(`Expected bigint but got ${typeof value}: ${String(value)}`)
    if (value < -BigInt('0x8000000000000000') || value > BigInt('0x7FFFFFFFFFFFFFFF'))
      throw new Error('Outside int64 range: ' + value)
    let one = BigInt(1)
    this.writeVarUint64(value < 0 ? ~(value << one) : value << one)
  }

  writeString(value: string): void {
    let codePoint
    let index = this.length
    // A UTF-16 code unit encodes to at most three UTF-8 bytes (a surrogate pair to four for two).
    this._capacity(index + value.length * 3 + 1)
    const data = this._data

    for (let i = 0; i < value.length; i++) {
      // Decode UTF-16
      let a = value.charCodeAt(i)
      if (i + 1 === value.length || a < 0xd800 || a >= 0xdc00) {
        codePoint = a
      } else {
        let b = value.charCodeAt(++i)
        codePoint = (a << 10) + b + (0x10000 - (0xd800 << 10) - 0xdc00)
      }

      // Strings are null-terminated
      if (codePoint === 0) {
        throw new Error('Cannot encode a string containing the null character')
      }

      // Encode UTF-8
      if (codePoint < 0x80) {
        data[index++] = codePoint
      } else if (codePoint < 0x800) {
        data[index++] = ((codePoint >> 6) & 0x1f) | 0xc0
        data[index++] = (codePoint & 0x3f) | 0x80
      } else {
        if (codePoint < 0x10000) {
          data[index++] = ((codePoint >> 12) & 0x0f) | 0xe0
        } else {
          data[index++] = ((codePoint >> 18) & 0x07) | 0xf0
          data[index++] = ((codePoint >> 12) & 0x3f) | 0x80
        }
        data[index++] = ((codePoint >> 6) & 0x3f) | 0x80
        data[index++] = (codePoint & 0x3f) | 0x80
      }
    }

    // Strings are null-terminated
    data[index++] = 0
    this.length = index
  }
}
