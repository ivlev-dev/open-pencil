/* eslint-disable max-lines -- schema compiler and decoder share one interpreter */
import { ByteBuffer } from './bb'
import type { Definition, DefinitionKind, Field, Schema } from './schema'
import { error, quote } from './util'

export type RuntimeValue =
  | boolean
  | number
  | string
  | bigint
  | Uint8Array
  | RuntimeMessage
  | RuntimeValue[]
export type RuntimeMessage = { [name: string]: RuntimeValue }
type RuntimeEnum = { [name: string]: string | number }
type DecodeFunction = (bb: ByteBuffer | Uint8Array) => RuntimeMessage
type EncodeFunction = (message: RuntimeMessage, bb?: ByteBuffer) => Uint8Array | undefined
type RuntimeEntry =
  | typeof ByteBuffer
  | CompiledSchema
  | RuntimeEnum
  | RuntimeValue
  | DecodeFunction
  | EncodeFunction
  | undefined
export type RuntimeCodec = {
  ByteBuffer: typeof ByteBuffer
  /** The tables the codec reads with, for scanners that pick single fields out of a message. */
  schema: CompiledSchema
  encodeMessage?: EncodeFunction
  decodeMessage?: DecodeFunction
  encodePaint?: EncodeFunction
  encodeNodeChange?: EncodeFunction
  [name: string]: RuntimeEntry
}

/**
 * Message types decoded as headers: only the named fields are read, and the rest stay in the
 * message bytes until `decodeWhole` reads the message in full. A large message of many such
 * messages then holds a little of each rather than every value of every one.
 */
export type HeaderFields = Readonly<Record<string, readonly string[]>>

/** What a field holds: a native type, or an enum, struct, or message of the schema. */
export const TYPE = {
  BOOL: 0,
  BYTE: 1,
  INT: 2,
  UINT: 3,
  FLOAT: 4,
  STRING: 5,
  INT64: 6,
  UINT64: 7,
  ENUM: 8,
  STRUCT: 9,
  MESSAGE: 10
} as const
export type TypeCode = (typeof TYPE)[keyof typeof TYPE]

const NATIVE_TYPES: ReadonlyMap<string, TypeCode> = new Map([
  ['bool', TYPE.BOOL],
  ['byte', TYPE.BYTE],
  ['int', TYPE.INT],
  ['uint', TYPE.UINT],
  ['float', TYPE.FLOAT],
  ['string', TYPE.STRING],
  ['int64', TYPE.INT64],
  ['uint64', TYPE.UINT64]
])

const KIND_TYPES: Readonly<Record<DefinitionKind, TypeCode>> = {
  ENUM: TYPE.ENUM,
  STRUCT: TYPE.STRUCT,
  MESSAGE: TYPE.MESSAGE
}

/** A field resolved once: its type as a number, and the definition behind it. */
export interface CompiledField {
  readonly name: string
  readonly id: number
  readonly position: number
  readonly isArray: boolean
  readonly isDeprecated: boolean
  readonly type: TypeCode
  /** The definition an enum, struct, or message field holds; null for a native type. */
  readonly definition: CompiledDefinition | null
  /** Whether a header of the owning message keeps this field. */
  readonly kept: boolean
  /** Reads this field's value, specialized at schema compile time. */
  read: (bb: ByteBuffer) => RuntimeValue
  /** Advances past this field's value, specialized at schema compile time. */
  skip: (bb: ByteBuffer) => void
}

export interface CompiledDefinition {
  readonly name: string
  readonly kind: DefinitionKind
  readonly fields: readonly CompiledField[]
  /** A message's fields by ID, with a hole at every ID the definition does not use. */
  readonly byId: ReadonlyArray<CompiledField | undefined>
  /** Each field's position in `fields`, by name. */
  readonly positions: ReadonlyMap<string, number>
  /** Each field by name, for encoding plain objects without a map lookup per key. */
  readonly fieldLookup: Readonly<Record<string, CompiledField>>
  /** An enum's member names by value. */
  readonly names: ReadonlyArray<string | undefined>
  /** An enum's values by member name. */
  readonly values: ReadonlyMap<string, number>
  /** Whether messages of this definition decode as headers. */
  readonly header: boolean
}

/**
 * A schema's definitions resolved into tables, and the one reader, skipper, and writer that
 * every codec and scanner shares; nothing is looked up by name while a message is read.
 */
export interface CompiledSchema {
  readonly definitions: readonly CompiledDefinition[]
  /** A definition by name; throws for one the schema lacks. */
  definition(name: string): CompiledDefinition
  /** One field's value, its array included; its shape follows the schema at run time. */
  read(field: CompiledField, bb: ByteBuffer): unknown
  /** Past one field's value, its array included. */
  skip(field: CompiledField, bb: ByteBuffer): void
  /** Past one value of a field's element type, ignoring the field's array flag. */
  skipValue(field: CompiledField, bb: ByteBuffer): void
  /** One field's value, its array included; a message field writes its own end marker. */
  write(field: CompiledField, value: RuntimeValue, bb: ByteBuffer): void
  /** A struct or message read in full, or as a header where the definition is one. */
  decode(definition: CompiledDefinition, bb: ByteBuffer): RuntimeMessage
  /** A struct or message written in full. */
  encode(definition: CompiledDefinition, message: RuntimeMessage, bb: ByteBuffer): void
}

/**
 * What a header needs to be read whole: the bytes it came from, where it starts in them, and
 * the decoder that reads every field. One hidden property keeps all three off the enumerable
 * object, so neither spread nor `structuredClone` copies them.
 */
const HEADER = Symbol('header')

interface HeaderMeta {
  readonly bytes: Uint8Array
  readonly start: number
  readonly whole: (bb: ByteBuffer) => RuntimeMessage
}

/**
 * A header read again in full from the bytes it came from, as a new message the caller owns,
 * or undefined for a message that was decoded whole.
 */
export function decodeWhole(message: object): RuntimeMessage | undefined {
  const meta = Reflect.get(message, HEADER) as HeaderMeta | undefined
  if (
    meta === undefined ||
    !(meta.bytes instanceof Uint8Array) ||
    typeof meta.start !== 'number' ||
    typeof meta.whole !== 'function'
  )
    return undefined
  const buffer = new ByteBuffer(meta.bytes)
  buffer.offset = meta.start
  return meta.whole(buffer)
}

function hideHeader(
  message: RuntimeMessage,
  bytes: Uint8Array,
  start: number,
  whole: (bb: ByteBuffer) => RuntimeMessage
): void {
  Reflect.defineProperty(message, HEADER, {
    value: { bytes, start, whole } satisfies HeaderMeta,
    enumerable: false
  })
}

function invalidMessage(): never {
  throw new Error('Attempted to parse invalid message')
}

function byPosition(left: CompiledField, right: CompiledField): number {
  return left.position - right.position
}

function compileDefinitions(schema: Schema, headers?: HeaderFields): CompiledDefinition[] {
  const byName = new Map<string, Definition>()
  for (const definition of schema.definitions) byName.set(definition.name, definition)
  const compiled = new Map<string, CompiledDefinition>()
  const definitions = schema.definitions.map((definition): CompiledDefinition => {
    const fields: CompiledField[] = []
    const byId: (CompiledField | undefined)[] = []
    const names: (string | undefined)[] = []
    const values = new Map<string, number>()
    const positions = new Map<string, number>()
    const fieldLookup = Object.create(null) as Record<string, CompiledField>
    if (definition.kind === 'ENUM')
      for (const field of definition.fields) {
        names[field.value] = field.name
        values.set(field.name, field.value)
      }
    const kept = headers?.[definition.name]
    const result: CompiledDefinition = {
      name: definition.name,
      kind: definition.kind,
      fields,
      byId,
      positions,
      fieldLookup,
      names,
      values,
      header: definition.kind === 'MESSAGE' && kept !== undefined
    }
    compiled.set(definition.name, result)
    return result
  })
  schema.definitions.forEach((definition, index) => {
    if (definition.kind === 'ENUM') return
    const target = definitions[index]
    const fields = target.fields as CompiledField[]
    const byId = target.byId as (CompiledField | undefined)[]
    const positions = target.positions as Map<string, number>
    const fieldLookup = target.fieldLookup as Record<string, CompiledField>
    const kept = headers?.[definition.name]
    for (const field of definition.fields) {
      const compiledField = compileField(field, kept, byName, compiled, fields.length)
      positions.set(field.name, fields.length)
      fields.push(compiledField)
      fieldLookup[field.name] = compiledField
      byId[field.value] = compiledField
    }
  })
  return definitions
}

function compileField(
  field: Field,
  kept: readonly string[] | undefined,
  byName: ReadonlyMap<string, Definition>,
  compiled: ReadonlyMap<string, CompiledDefinition>,
  position: number
): CompiledField {
  const type = field.type
  if (type === null)
    error('Invalid type null for field ' + quote(field.name), field.line, field.column)
  const native = NATIVE_TYPES.get(type)
  const definition = native === undefined ? byName.get(type) : undefined
  if (native === undefined && !definition)
    error(
      'Invalid type ' + quote(type) + ' for field ' + quote(field.name),
      field.line,
      field.column
    )
  return {
    name: field.name,
    id: field.value,
    position,
    isArray: field.isArray,
    isDeprecated: field.isDeprecated,
    type: native ?? KIND_TYPES[(definition as Definition).kind],
    definition: definition ? (compiled.get(definition.name) ?? null) : null,
    kept: kept === undefined || kept.includes(field.name),
    read: invalidRead,
    skip: invalidSkip
  }
}

function invalidSkip(): never {
  invalidMessage()
}

function invalidRead(): never {
  invalidMessage()
}

export function compileSchemaTables(
  schema: Schema,
  headers?: HeaderFields,
  options?: { readonly preserveUnknownEnums?: boolean }
): CompiledSchema {
  const preserveUnknownEnums = options?.preserveUnknownEnums
  const definitions = compileDefinitions(schema, headers)
  const byName = new Map(definitions.map((definition) => [definition.name, definition]))
  /**
   * How many whole decodes are running. A message type can nest itself, as instance overrides
   * are records too, and a message read whole is read whole all the way down.
   */
  let wholeDepth = 0
  let headerDepth = 0
  const wholeDecoders = new WeakMap<CompiledDefinition, (bb: ByteBuffer) => RuntimeMessage>()

  const definition = (name: string): CompiledDefinition => {
    const found = byName.get(name)
    if (!found) error('Invalid type ' + quote(name), 0, 0)
    return found
  }

  const zeroWidth = new Map<CompiledDefinition, boolean>()
  const isZeroWidth = (field: CompiledField): boolean => {
    const target = field.definition
    if (target?.kind !== 'STRUCT') return false
    const known = zeroWidth.get(target)
    if (known !== undefined) return known
    // Even an empty array encodes its count. Only by-value structs can take no bytes.
    const empty = target.fields.every((inner) => !inner.isArray && isZeroWidth(inner))
    zeroWidth.set(target, empty)
    return empty
  }

  const skipPrimitive = {
    bool: (bb: ByteBuffer): void => void bb.readByte(),
    int: (bb: ByteBuffer): void => bb.skipVarUint(),
    float: (bb: ByteBuffer): void => bb.skipVarFloat(),
    string: (bb: ByteBuffer): void => bb.skipString(),
    int64: (bb: ByteBuffer): void => bb.skipVarUint64()
  }
  const primitiveSkip = (type: TypeCode): ((bb: ByteBuffer) => void) | undefined => {
    switch (type) {
      case TYPE.BOOL:
      case TYPE.BYTE:
        return skipPrimitive.bool
      case TYPE.INT:
      case TYPE.UINT:
      case TYPE.ENUM:
        return skipPrimitive.int
      case TYPE.FLOAT:
        return skipPrimitive.float
      case TYPE.STRING:
        return skipPrimitive.string
      case TYPE.INT64:
      case TYPE.UINT64:
        return skipPrimitive.int64
      default:
        return undefined
    }
  }

  /** Skips one struct or message value; built lazily so recursive messages can name themselves. */
  const definitionSkips = new WeakMap<CompiledDefinition, (bb: ByteBuffer) => void>()
  const definitionSkip = (target: CompiledDefinition): ((bb: ByteBuffer) => void) => {
    let skip = definitionSkips.get(target)
    if (!skip) {
      if (target.kind === 'STRUCT') {
        const fields = target.fields
        skip = (bb) => {
          for (let i = 0; i < fields.length; i++) fields[i].skip(bb)
        }
      } else {
        const byId = target.byId
        skip = (bb) => {
          let id = bb.readVarUint()
          while (id !== 0) {
            const inner = byId[id]
            if (!inner) invalidMessage()
            inner.skip(bb)
            id = bb.readVarUint()
          }
        }
      }
      definitionSkips.set(target, skip)
    }
    return skip
  }

  /**
   * Each field's skip is specialized at compile time for its type and array flag, so skipping a
   * value has no type switch or schema lookup; arrays skip in bulk and share their readers.
   */
  const elementSkips = new WeakMap<CompiledField, (bb: ByteBuffer) => void>()
  const readSkippedLength = (bb: ByteBuffer): number => {
    const length = bb.readVarUint()
    // Every element must take a byte, or a few bytes could claim any number of elements.
    if (length > bb.length - bb.offset) invalidMessage()
    return length
  }
  const skipByteArray = (bb: ByteBuffer): void => bb.skipByteArray()
  const primitiveArraySkips = new Map<TypeCode, (bb: ByteBuffer) => void>()
  const primitiveArraySkip = (type: TypeCode): ((bb: ByteBuffer) => void) | undefined => {
    const known = primitiveArraySkips.get(type)
    if (known) return known
    let skip: (bb: ByteBuffer) => void
    switch (type) {
      case TYPE.BOOL:
        skip = (bb) => bb.skipBytes(readSkippedLength(bb))
        break
      case TYPE.INT:
      case TYPE.UINT:
      case TYPE.ENUM:
        skip = (bb) => bb.skipVarUints(readSkippedLength(bb))
        break
      case TYPE.FLOAT:
        skip = (bb) => bb.skipVarFloats(readSkippedLength(bb))
        break
      case TYPE.STRING:
        skip = (bb) => bb.skipStrings(readSkippedLength(bb))
        break
      case TYPE.INT64:
      case TYPE.UINT64:
        skip = (bb) => bb.skipVarUint64s(readSkippedLength(bb))
        break
      default:
        return undefined
    }
    primitiveArraySkips.set(type, skip)
    return skip
  }
  const compositeArraySkips = new WeakMap<CompiledDefinition, (bb: ByteBuffer) => void>()
  const installSkips = (): void => {
    for (const definition of definitions) {
      for (const field of definition.fields) {
        const primitive = primitiveSkip(field.type)
        const target = field.definition
        let element: (bb: ByteBuffer) => void
        if (primitive) {
          element = primitive
        } else {
          element = definitionSkip(target as CompiledDefinition)
        }
        elementSkips.set(field, element)
        if (!field.isArray) {
          field.skip = element
          continue
        }
        if (field.type === TYPE.BYTE) {
          field.skip = skipByteArray
          continue
        }
        const primitiveArray = primitiveArraySkip(field.type)
        if (primitiveArray) {
          field.skip = primitiveArray
          continue
        }
        const skipOne = element
        let arraySkip = compositeArraySkips.get(target as CompiledDefinition)
        if (!arraySkip) {
          const zero = isZeroWidth(field)
          arraySkip = (bb) => {
            const length = bb.readVarUint()
            if (length > bb.length - bb.offset || (length > 0 && zero)) invalidMessage()
            for (let i = 0; i < length; i++) skipOne(bb)
          }
          compositeArraySkips.set(target as CompiledDefinition, arraySkip)
        }
        field.skip = arraySkip
      }
    }
  }
  installSkips()

  const skip = (field: CompiledField, bb: ByteBuffer): void => {
    field.skip(bb)
  }
  const skipValue = (field: CompiledField, bb: ByteBuffer): void => {
    const element = elementSkips.get(field)
    if (element) element(bb)
    else invalidMessage()
  }

  const decode = (target: CompiledDefinition, bb: ByteBuffer): RuntimeMessage => {
    const result: RuntimeMessage = {}
    const fields = target.fields
    if (target.kind === 'STRUCT') {
      for (let i = 0; i < fields.length; i++) {
        const field = fields[i]
        if (field.isDeprecated) field.skip(bb)
        else result[field.name] = field.read(bb)
      }
      return result
    }
    const asHeader = target.header && wholeDepth === 0
    const byId = target.byId
    if (asHeader) {
      // Only a record the reader hands back is read again whole later; an override nested in a
      // header is read as part of its outer record's bytes.
      if (headerDepth === 0) hideHeader(result, bb.bytes, bb.offset, wholeDecoder(target))
      headerDepth++
      try {
        let id = bb.readVarUint()
        while (id !== 0) {
          const field = byId[id] ?? invalidMessage()
          if (!field.kept || field.isDeprecated) field.skip(bb)
          else result[field.name] = field.read(bb)
          id = bb.readVarUint()
        }
      } finally {
        headerDepth--
      }
      return result
    }
    let id = bb.readVarUint()
    while (id !== 0) {
      const field = byId[id] ?? invalidMessage()
      if (field.isDeprecated) field.skip(bb)
      else result[field.name] = field.read(bb)
      id = bb.readVarUint()
    }
    return result
  }

  const wholeDecoder = (target: CompiledDefinition): ((bb: ByteBuffer) => RuntimeMessage) => {
    let whole = wholeDecoders.get(target)
    if (!whole) {
      whole = (bb) => {
        wholeDepth++
        try {
          return decode(target, bb)
        } finally {
          wholeDepth--
        }
      }
      wholeDecoders.set(target, whole)
    }
    return whole
  }

  /**
   * Reads are specialized at compile time and shared by type or target definition, so decoding
   * has no type switch or schema lookup and keeps call sites monomorphic.
   */
  const installReads = (): void => {
    const primitiveReads = {
      bool: (bb: ByteBuffer): RuntimeValue => !!bb.readByte(),
      byte: (bb: ByteBuffer): RuntimeValue => bb.readByte(),
      int: (bb: ByteBuffer): RuntimeValue => bb.readVarInt(),
      uint: (bb: ByteBuffer): RuntimeValue => bb.readVarUint(),
      float: (bb: ByteBuffer): RuntimeValue => bb.readVarFloat(),
      string: (bb: ByteBuffer): RuntimeValue => bb.readString(),
      int64: (bb: ByteBuffer): RuntimeValue => bb.readVarInt64(),
      uint64: (bb: ByteBuffer): RuntimeValue => bb.readVarUint64()
    }
    const primitiveRead = (type: TypeCode): ((bb: ByteBuffer) => RuntimeValue) | undefined => {
      switch (type) {
        case TYPE.BOOL:
          return primitiveReads.bool
        case TYPE.BYTE:
          return primitiveReads.byte
        case TYPE.INT:
          return primitiveReads.int
        case TYPE.UINT:
          return primitiveReads.uint
        case TYPE.FLOAT:
          return primitiveReads.float
        case TYPE.STRING:
          return primitiveReads.string
        case TYPE.INT64:
          return primitiveReads.int64
        case TYPE.UINT64:
          return primitiveReads.uint64
        default:
          return undefined
      }
    }
    const enumReaders = new WeakMap<CompiledDefinition, (bb: ByteBuffer) => RuntimeValue>()
    const enumReader = (target: CompiledDefinition): ((bb: ByteBuffer) => RuntimeValue) => {
      let reader = enumReaders.get(target)
      if (!reader) {
        const names = target.names
        reader = preserveUnknownEnums
          ? (bb) => {
              const code = bb.readVarUint()
              return names[code] ?? code
            }
          : (bb) => names[bb.readVarUint()] as RuntimeValue
        enumReaders.set(target, reader)
      }
      return reader
    }
    const objectReaders = new WeakMap<CompiledDefinition, (bb: ByteBuffer) => RuntimeValue>()
    const objectReader = (target: CompiledDefinition): ((bb: ByteBuffer) => RuntimeValue) => {
      let reader = objectReaders.get(target)
      if (!reader) {
        reader = (bb) => decode(target, bb)
        objectReaders.set(target, reader)
      }
      return reader
    }
    const primitiveArrayReaders = new Map<TypeCode, (bb: ByteBuffer) => RuntimeValue>()
    const primitiveArrayReader = (
      type: TypeCode
    ): ((bb: ByteBuffer) => RuntimeValue) | undefined => {
      const known = primitiveArrayReaders.get(type)
      if (known) return known
      let readElement: ((bb: ByteBuffer) => RuntimeValue) | undefined
      switch (type) {
        case TYPE.BOOL:
          readElement = primitiveReads.bool
          break
        case TYPE.INT:
          readElement = primitiveReads.int
          break
        case TYPE.UINT:
          readElement = primitiveReads.uint
          break
        case TYPE.FLOAT:
          readElement = primitiveReads.float
          break
        case TYPE.STRING:
          readElement = primitiveReads.string
          break
        case TYPE.INT64:
          readElement = primitiveReads.int64
          break
        case TYPE.UINT64:
          readElement = primitiveReads.uint64
          break
        default:
          return undefined
      }
      const reader = (bb: ByteBuffer): RuntimeValue => {
        const length = bb.readVarUint()
        // Every element must take a byte, or a few bytes could claim any number of elements.
        if (length > bb.length - bb.offset) invalidMessage()
        // eslint-disable-next-line unicorn/no-new-array -- preallocate the dense decoded array
        const values = new Array<RuntimeValue>(length)
        for (let i = 0; i < length; i++) values[i] = readElement(bb)
        return values
      }
      primitiveArrayReaders.set(type, reader)
      return reader
    }
    const objectArrayReaders = new WeakMap<CompiledDefinition, (bb: ByteBuffer) => RuntimeValue>()
    const readByteArray = (bb: ByteBuffer): RuntimeValue => bb.readByteArray()
    for (const definition of definitions) {
      for (const field of definition.fields) {
        const primitive = primitiveRead(field.type)
        let readElement: (bb: ByteBuffer) => RuntimeValue
        if (primitive) {
          readElement = primitive
        } else if (field.type === TYPE.ENUM) {
          readElement = enumReader(field.definition as CompiledDefinition)
        } else {
          readElement = objectReader(field.definition as CompiledDefinition)
        }
        if (!field.isArray) {
          field.read = readElement
          continue
        }
        if (field.type === TYPE.BYTE) {
          field.read = readByteArray
          continue
        }
        const primitiveArray = primitiveArrayReader(field.type)
        if (primitiveArray) {
          field.read = primitiveArray
          continue
        }
        const target = field.definition as CompiledDefinition
        let reader = objectArrayReaders.get(target)
        if (!reader) {
          const zero = isZeroWidth(field)
          reader = (bb): RuntimeValue => {
            const length = bb.readVarUint()
            // Every element must take a byte, or a few bytes could claim any number of elements.
            if (length > bb.length - bb.offset || (length > 0 && zero)) invalidMessage()
            // eslint-disable-next-line unicorn/no-new-array -- preallocate the dense decoded array
            const values = new Array<RuntimeValue>(length)
            for (let i = 0; i < length; i++) values[i] = readElement(bb)
            return values
          }
          objectArrayReaders.set(target, reader)
        }
        field.read = reader
      }
    }
  }
  installReads()

  const read = (field: CompiledField, bb: ByteBuffer): RuntimeValue => field.read(bb)

  const writeValue = (field: CompiledField, value: RuntimeValue, bb: ByteBuffer): void => {
    switch (field.type) {
      case TYPE.BOOL:
      case TYPE.BYTE:
        bb.writeByte(value as number)
        return
      case TYPE.INT:
        bb.writeVarInt(value as number)
        return
      case TYPE.UINT:
        bb.writeVarUint(value as number)
        return
      case TYPE.FLOAT:
        bb.writeVarFloat(value as number)
        return
      case TYPE.STRING:
        bb.writeString(value as string)
        return
      case TYPE.INT64:
        bb.writeVarInt64(value as bigint | string)
        return
      case TYPE.UINT64:
        bb.writeVarUint64(value as bigint | string)
        return
      case TYPE.ENUM: {
        const target = field.definition as CompiledDefinition
        const encoded =
          preserveUnknownEnums && typeof value === 'number' && Object.is(value, value >>> 0)
            ? value
            : target.values.get(value as string)
        if (encoded === undefined)
          throw new Error(
            'Invalid value ' + JSON.stringify(value) + ' for enum ' + quote(target.name)
          )
        bb.writeVarUint(encoded)
        return
      }
      default:
        encode(field.definition as CompiledDefinition, value as RuntimeMessage, bb)
    }
  }

  const write = (field: CompiledField, value: RuntimeValue, bb: ByteBuffer): void => {
    if (!field.isArray) {
      writeValue(field, value, bb)
      return
    }
    if (field.type === TYPE.BYTE) {
      bb.writeByteArray(value as Uint8Array)
      return
    }
    const values = value as RuntimeValue[]
    if (values.length > 0 && isZeroWidth(field)) invalidMessage()
    bb.writeVarUint(values.length)
    for (let i = 0; i < values.length; i++) writeValue(field, values[i], bb)
  }

  /**
   * The fields a message may hold, in the schema's order. A message type such as `NodeChange` has
   * hundreds of fields and a layer sets a few of them, so asking a message for every field, most
   * of them absent, costs more than the writing; a plain object names its own, non-enumerable
   * ones included. Any other object may inherit fields, so it is asked for each.
   */
  const fieldsIn = (
    target: CompiledDefinition,
    message: RuntimeMessage
  ): readonly CompiledField[] => {
    const prototype: unknown = Object.getPrototypeOf(message)
    if (prototype !== Object.prototype && prototype !== null) return target.fields
    const names = Object.getOwnPropertyNames(message)
    const lookup = target.fieldLookup
    const present: CompiledField[] = []
    for (let i = 0; i < names.length; i++) {
      const field = lookup[names[i]]
      if (field !== undefined) present.push(field)
    }
    if (present.length > 1) present.sort(byPosition)
    return present
  }

  const encodeMessage = (target: CompiledDefinition, message: RuntimeMessage, bb: ByteBuffer) => {
    const fields = fieldsIn(target, message)
    for (let i = 0; i < fields.length; i++) {
      const field = fields[i]
      if (field.isDeprecated) continue
      const value = message[field.name]
      if (value == null) continue
      bb.writeVarUint(field.id)
      write(field, value, bb)
    }
    bb.writeVarUint(0)
  }

  const encode = (target: CompiledDefinition, message: RuntimeMessage, bb: ByteBuffer): void => {
    if (target.kind === 'MESSAGE') {
      encodeMessage(target, message, bb)
      return
    }
    const fields = target.fields
    for (let i = 0; i < fields.length; i++) {
      const field = fields[i]
      if (field.isDeprecated) continue
      const value = message[field.name]
      if (value == null) throw new Error('Missing required field ' + quote(field.name))
      write(field, value, bb)
    }
  }

  return { definitions, definition, read, skip, skipValue, write, decode, encode }
}

/**
 * Interprets a schema through its compiled tables instead of generating and `eval`-ing a
 * per-schema decoder/encoder (as `compileSchemaJS` + `new Function` do). A `new Function(...)`-
 * built codec is indistinguishable from `eval` to a CSP: embedders that run under `script-src`
 * without `unsafe-eval` (e.g. a sandboxed plugin host) cannot call `compileSchema` at all
 * otherwise. The tables produce byte-identical output to the generated code: same field order,
 * same tag/no-tag rules for MESSAGE vs STRUCT, same deprecated-field skip behavior.
 */
export function compileSchemaRuntime(schema: Schema, headers?: HeaderFields): RuntimeCodec {
  const compiled = compileSchemaTables(schema, headers)
  const codec: RuntimeCodec = { ByteBuffer, schema: compiled }
  for (const definition of compiled.definitions) {
    if (definition.kind === 'ENUM') {
      const value: RuntimeEnum = {}
      for (const [name, member] of definition.values) {
        value[name] = member
        value[member] = name
      }
      codec[definition.name] = value
      continue
    }
    codec['decode' + definition.name] = (bb: ByteBuffer | Uint8Array): RuntimeMessage =>
      compiled.decode(definition, bb instanceof codec.ByteBuffer ? bb : new codec.ByteBuffer(bb))
    codec['encode' + definition.name] = (
      message: RuntimeMessage,
      bb?: ByteBuffer
    ): Uint8Array | undefined => {
      const buffer = bb ?? new codec.ByteBuffer()
      compiled.encode(definition, message, buffer)
      return bb ? undefined : buffer.toUint8Array()
    }
  }
  return codec
}
