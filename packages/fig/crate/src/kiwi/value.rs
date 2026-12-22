//! A schema-driven dynamic Kiwi value: a whole message decoded into its fields and arrays, with
//! field order and enum numbers kept as the file has them, and encoded back without the typed
//! model. Field names, types, and member names are always read from the schema the caller passes.

use super::encode::{EncodeError, Encoder};
use super::{
    BOOL, BYTE, Definition, DefinitionKind, FLOAT, INT, INT64, MAX_DEPTH, Malformed, Reader,
    Result, STRING, Schema, UINT, UINT64,
};
use crate::kiwi::text;

/// One value of a Kiwi type.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Byte(u8),
    Int(i32),
    Uint(u32),
    Float(f32),
    String(String),
    Int64(i64),
    Uint64(u64),
    /// An enum member by its wire number, including members the schema does not name.
    Enum(u32),
    /// A struct's fields in schema order.
    Struct(Vec<Self>),
    /// A message's set fields, in wire order.
    Message(Vec<MessageField>),
    /// An array other than `byte[]`, in wire order.
    Array(Vec<Self>),
    /// A `byte[]`.
    Bytes(Vec<u8>),
}

/// One field a decoded message sets.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageField {
    /// The field's id on the wire, not its position in the schema.
    pub id: u32,
    pub value: Value,
}

/// Decodes the message of schema definition `definition` from `data` at `at`.
pub fn decode_message_at(
    schema: &Schema,
    data: &[u8],
    at: usize,
    definition: usize,
) -> Result<Value> {
    let ty = i32::try_from(definition).map_err(|_| Malformed)?;
    let mut reader = Reader::at(data, at);
    decode_typed(schema, &mut reader, ty, false, 0)
}

/// Decodes the message of schema definition `definition`, which starts at `data[0]`.
pub fn decode_message(schema: &Schema, definition: usize, data: &[u8]) -> Result<Value> {
    decode_message_at(schema, data, 0, definition)
}

/// Encodes `value` as the message of schema definition `definition`.
pub fn encode_message(
    schema: &Schema,
    definition: usize,
    value: &Value,
) -> std::result::Result<Vec<u8>, EncodeError> {
    let mut out = Encoder::new();
    encode_message_into(schema, definition, value, &mut out)?;
    Ok(out.into_bytes())
}

/// Encodes `value` as the message of schema definition `definition`, appending it to `out`.
pub fn encode_message_into(
    schema: &Schema,
    definition: usize,
    value: &Value,
    out: &mut Encoder,
) -> std::result::Result<(), EncodeError> {
    let ty = i32::try_from(definition)
        .map_err(|_| EncodeError::Schema(format!("message definition {definition}")))?;
    encode_typed(schema, ty, false, value, out, 0)
}

fn definition_of(schema: &Schema, ty: i32) -> Result<&Definition> {
    let at = usize::try_from(ty).map_err(|_| Malformed)?;
    schema.definitions.get(at).ok_or(Malformed)
}

fn encode_definition(schema: &Schema, ty: i32) -> std::result::Result<&Definition, EncodeError> {
    let at = usize::try_from(ty)
        .map_err(|_| EncodeError::Schema(format!("type {ty} does not exist")))?;
    schema
        .definitions
        .get(at)
        .ok_or_else(|| EncodeError::Schema(format!("type {ty} does not exist")))
}

fn decode_typed(
    schema: &Schema,
    reader: &mut Reader<'_>,
    ty: i32,
    is_array: bool,
    depth: u32,
) -> Result<Value> {
    if is_array {
        if ty == BYTE {
            let length = usize::try_from(reader.varuint()?).map_err(|_| Malformed)?;
            if length > reader.data.len().saturating_sub(reader.position) {
                return Err(Malformed);
            }
            let end = reader.position.checked_add(length).ok_or(Malformed)?;
            let bytes = reader.data.get(reader.position..end).ok_or(Malformed)?;
            reader.position = end;
            return Ok(Value::Bytes(bytes.to_vec()));
        }
        let count = usize::try_from(reader.varuint()?).map_err(|_| Malformed)?;
        // Every element takes at least one byte, so a count past the bytes left is damaged.
        if count > reader.data.len().saturating_sub(reader.position) {
            return Err(Malformed);
        }
        let mut values = Vec::new();
        for _ in 0..count {
            values.push(decode_typed(schema, reader, ty, false, depth)?);
        }
        return Ok(Value::Array(values));
    }
    match ty {
        BOOL => Ok(Value::Bool(reader.bool()?)),
        BYTE => Ok(Value::Byte(reader.byte()?)),
        INT => Ok(Value::Int(reader.varint()?)),
        UINT => Ok(Value::Uint(reader.varuint()?)),
        FLOAT => Ok(Value::Float(reader.float()?)),
        STRING => {
            let span = reader.span()?;
            let bytes = reader.data.get(span.range()).ok_or(Malformed)?;
            Ok(Value::String(text(bytes).into_owned()))
        }
        INT64 => Ok(Value::Int64(reader.varint64()?)),
        UINT64 => Ok(Value::Uint64(reader.varuint64()?)),
        _ => {
            let definition = definition_of(schema, ty)?;
            match definition.kind {
                DefinitionKind::Enum => Ok(Value::Enum(reader.varuint()?)),
                DefinitionKind::Struct => {
                    enter(depth)?;
                    let mut values = Vec::with_capacity(definition.fields.len());
                    for field in &definition.fields {
                        values.push(decode_typed(
                            schema,
                            reader,
                            field.ty,
                            field.is_array,
                            depth + 1,
                        )?);
                    }
                    Ok(Value::Struct(values))
                }
                DefinitionKind::Message => {
                    enter(depth)?;
                    let mut fields = Vec::new();
                    loop {
                        let id = reader.varuint()?;
                        if id == 0 {
                            break;
                        }
                        let (_, field) = definition.field_by_id(id)?;
                        let value =
                            decode_typed(schema, reader, field.ty, field.is_array, depth + 1)?;
                        fields.push(MessageField { id, value });
                    }
                    Ok(Value::Message(fields))
                }
            }
        }
    }
}

fn enter(depth: u32) -> Result<()> {
    if depth >= MAX_DEPTH {
        return Err(Malformed);
    }
    Ok(())
}

fn encode_typed(
    schema: &Schema,
    ty: i32,
    is_array: bool,
    value: &Value,
    out: &mut Encoder,
    depth: u32,
) -> std::result::Result<(), EncodeError> {
    if is_array {
        if ty == BYTE {
            return match value {
                Value::Bytes(bytes) => out.write_byte_array(bytes),
                Value::Array(items) => {
                    let mut bytes = Vec::with_capacity(items.len());
                    for item in items {
                        match item {
                            Value::Byte(byte) => bytes.push(*byte),
                            _ => {
                                return Err(EncodeError::Type(String::from(
                                    "a byte array expects byte elements",
                                )));
                            }
                        }
                    }
                    out.write_byte_array(&bytes)
                }
                _ => Err(EncodeError::Type(String::from("expected a byte array"))),
            };
        }
        let Value::Array(items) = value else {
            return Err(EncodeError::Type(String::from("expected an array")));
        };
        out.write_length(items.len())?;
        for item in items {
            encode_typed(schema, ty, false, item, out, depth)?;
        }
        return Ok(());
    }
    match ty {
        BOOL => match value {
            Value::Bool(value) => {
                out.write_bool(*value);
                Ok(())
            }
            _ => Err(EncodeError::Type(String::from("expected a bool"))),
        },
        BYTE => match value {
            Value::Byte(value) => {
                out.write_byte(*value);
                Ok(())
            }
            _ => Err(EncodeError::Type(String::from("expected a byte"))),
        },
        INT => match value {
            Value::Int(value) => {
                out.write_varint(*value);
                Ok(())
            }
            _ => Err(EncodeError::Type(String::from("expected an int"))),
        },
        UINT => match value {
            Value::Uint(value) => {
                out.write_varuint(*value);
                Ok(())
            }
            _ => Err(EncodeError::Type(String::from("expected a uint"))),
        },
        FLOAT => match value {
            Value::Float(value) => {
                out.write_float(*value);
                Ok(())
            }
            _ => Err(EncodeError::Type(String::from("expected a float"))),
        },
        STRING => match value {
            Value::String(value) => out.write_string(value),
            _ => Err(EncodeError::Type(String::from("expected a string"))),
        },
        INT64 => match value {
            Value::Int64(value) => {
                out.write_varint64(*value);
                Ok(())
            }
            _ => Err(EncodeError::Type(String::from("expected an int64"))),
        },
        UINT64 => match value {
            Value::Uint64(value) => {
                out.write_varuint64(*value);
                Ok(())
            }
            _ => Err(EncodeError::Type(String::from("expected a uint64"))),
        },
        _ => {
            let definition = encode_definition(schema, ty)?;
            match definition.kind {
                DefinitionKind::Enum => match value {
                    Value::Enum(code) => {
                        out.write_varuint(*code);
                        Ok(())
                    }
                    Value::String(name) => {
                        let member = definition
                            .fields
                            .iter()
                            .find(|member| member.name == *name)
                            .ok_or_else(|| {
                                EncodeError::Schema(format!(
                                    "enum member {}::{name}",
                                    definition.name
                                ))
                            })?;
                        out.write_varuint(member.id);
                        Ok(())
                    }
                    _ => Err(EncodeError::Type(format!(
                        "expected a member of enum {}",
                        definition.name
                    ))),
                },
                DefinitionKind::Struct => {
                    enter_encode(depth)?;
                    let Value::Struct(values) = value else {
                        return Err(EncodeError::Type(format!(
                            "expected struct {}",
                            definition.name
                        )));
                    };
                    let mut fields = definition.fields.iter();
                    let mut values = values.iter();
                    loop {
                        match (fields.next(), values.next()) {
                            (Some(field), Some(value)) => encode_typed(
                                schema,
                                field.ty,
                                field.is_array,
                                value,
                                out,
                                depth + 1,
                            )?,
                            (Some(field), None) => {
                                return Err(EncodeError::MissingField(format!(
                                    "{}::{}",
                                    definition.name, field.name
                                )));
                            }
                            (None, Some(_)) => {
                                return Err(EncodeError::Type(format!(
                                    "struct {} has more values than fields",
                                    definition.name
                                )));
                            }
                            (None, None) => break,
                        }
                    }
                    Ok(())
                }
                DefinitionKind::Message => {
                    enter_encode(depth)?;
                    let Value::Message(fields) = value else {
                        return Err(EncodeError::Type(format!(
                            "expected message {}",
                            definition.name
                        )));
                    };
                    for field in fields {
                        let (_, declared) = definition
                            .field_by_id(field.id)
                            .map_err(|_| EncodeError::UnknownField(field.id))?;
                        out.write_varuint(field.id);
                        encode_typed(
                            schema,
                            declared.ty,
                            declared.is_array,
                            &field.value,
                            out,
                            depth + 1,
                        )?;
                    }
                    out.write_varuint(0);
                    Ok(())
                }
            }
        }
    }
}

fn enter_encode(depth: u32) -> std::result::Result<(), EncodeError> {
    if depth >= MAX_DEPTH {
        return Err(EncodeError::Depth);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// enum E { A = 0; B = 1; } struct P { float x; float y; string label; }
    /// message M { uint u = 1; int i = 2; string s = 3; E e = 4; P p = 5; uint[] xs = 6;
    ///             E[] es = 7; byte[] raw = 8; }
    fn schema() -> Schema {
        Schema::parse(&[
            3, b'E', 0, 0, 2, b'A', 0, 0, 0, 0, b'B', 0, 0, 0, 1, //
            b'P', 0, 1, 3, b'x', 0, 9, 0, 0, b'y', 0, 9, 0, 0, b'l', b'a', b'b', b'e', b'l', 0, 11,
            0, 0, //
            b'M', 0, 2, 8, //
            b'u', 0, 7, 0, 1, //
            b'i', 0, 5, 0, 2, //
            b's', 0, 11, 0, 3, //
            b'e', 0, 0, 0, 4, //
            b'p', 0, 2, 0, 5, //
            b'x', b's', 0, 7, 1, 6, //
            b'e', b's', 0, 0, 1, 7, //
            b'r', b'a', b'w', 0, 3, 1, 8,
        ])
        .unwrap()
    }

    #[test]
    fn round_trips_primitives_structs_arrays_and_enums() {
        let schema = schema();
        let message = schema.definition("M").unwrap();
        let value = Value::Message(vec![
            MessageField {
                id: 1,
                value: Value::Uint(150),
            },
            MessageField {
                id: 2,
                value: Value::Int(-2),
            },
            MessageField {
                id: 3,
                value: Value::String(String::from("hi")),
            },
            MessageField {
                id: 4,
                value: Value::Enum(1),
            },
            MessageField {
                id: 5,
                value: Value::Struct(vec![
                    Value::Float(1.0),
                    Value::Float(0.0),
                    Value::String(String::from("point")),
                ]),
            },
            MessageField {
                id: 6,
                value: Value::Array(vec![Value::Uint(7), Value::Uint(8)]),
            },
            MessageField {
                id: 7,
                value: Value::Array(vec![Value::Enum(0), Value::Enum(1)]),
            },
            MessageField {
                id: 8,
                value: Value::Bytes(vec![9, 9]),
            },
        ]);
        let bytes = encode_message(&schema, message, &value).unwrap();
        let decoded = decode_message(&schema, message, &bytes).unwrap();
        assert_eq!(decoded, value);
        assert_eq!(encode_message(&schema, message, &decoded).unwrap(), bytes);
    }

    #[test]
    fn keeps_field_order_and_unknown_enum_members() {
        let schema = schema();
        let message = schema.definition("M").unwrap();
        // Fields out of schema order, and an enum member the schema does not name.
        let value = Value::Message(vec![
            MessageField {
                id: 4,
                value: Value::Enum(9),
            },
            MessageField {
                id: 1,
                value: Value::Uint(3),
            },
        ]);
        let bytes = encode_message(&schema, message, &value).unwrap();
        assert_eq!(bytes[0], 4); // the enum field first, as the value lists it
        assert_eq!(decode_message(&schema, message, &bytes).unwrap(), value);
        assert_eq!(encode_message(&schema, message, &value).unwrap(), bytes);
    }

    #[test]
    fn keeps_fields_the_typed_model_leaves_out() {
        let schema = schema();
        let message = schema.definition("M").unwrap();
        // No field id 9 in the schema: decoding refuses it rather than guessing.
        assert_eq!(decode_message(&schema, message, &[9, 1, 0]), Err(Malformed));
        assert_eq!(
            encode_message(
                &schema,
                message,
                &Value::Message(vec![MessageField {
                    id: 9,
                    value: Value::Uint(1),
                }])
            ),
            Err(EncodeError::UnknownField(9))
        );
    }

    #[test]
    fn reports_bad_values_without_panicking() {
        let schema = schema();
        let message = schema.definition("M").unwrap();
        assert_eq!(
            encode_message(
                &schema,
                message,
                &Value::Message(vec![MessageField {
                    id: 1,
                    value: Value::Int(1),
                }])
            ),
            Err(EncodeError::Type(String::from("expected a uint")))
        );
        assert_eq!(
            encode_message(
                &schema,
                message,
                &Value::Message(vec![MessageField {
                    id: 5,
                    value: Value::Struct(vec![Value::Float(1.0)]),
                }])
            ),
            Err(EncodeError::MissingField(String::from("P::y")))
        );
        assert_eq!(
            encode_message(
                &schema,
                message,
                &Value::Message(vec![MessageField {
                    id: 3,
                    value: Value::String(String::from("a\0b")),
                }])
            ),
            Err(EncodeError::NullCharacter)
        );
        // Truncated and absurd inputs.
        assert_eq!(decode_message(&schema, message, &[1]), Err(Malformed));
        assert_eq!(
            decode_message(&schema, message, &[8, 0xff, 0xff, 0xff, 0x03]),
            Err(Malformed)
        );
    }

    #[test]
    fn bounds_recursive_values_by_depth() {
        // message R { R inner = 1; }
        let schema = Schema::parse(&[1, b'R', 0, 2, 1, b'i', 0, 0, 0, 1]).unwrap();
        let mut value = Value::Message(Vec::new());
        for _ in 0..MAX_DEPTH + 1 {
            value = Value::Message(vec![MessageField { id: 1, value }]);
        }
        assert_eq!(encode_message(&schema, 0, &value), Err(EncodeError::Depth));
    }
}
