//! Kiwi as a serde format: any `Serialize` type whose shape follows the schema is written
//! straight to Kiwi bytes, the counterpart of `kiwi/de.rs`. Message fields are optional and
//! omitted when `None`; struct fields are all required and written in schema order.

use core::fmt;
use serde::ser::{self, Serialize, SerializeMap, SerializeSeq, SerializeStruct};

use super::encode::{EncodeError, Encoder};
use super::{
    BOOL, BYTE, Definition, DefinitionKind, FLOAT, INT, INT64, MAX_DEPTH, STRING, Schema, UINT,
    UINT64,
};

/// Encodes `value` as the message of schema definition `definition`.
pub fn to_message<T: Serialize + ?Sized>(
    schema: &Schema,
    definition: usize,
    value: &T,
) -> Result<Vec<u8>, EncodeError> {
    let ty = i32::try_from(definition)
        .map_err(|_| EncodeError::Schema(format!("message definition {definition}")))?;
    let mut out = Encoder::new();
    to_typed(schema, ty, false, value, &mut out)?;
    Ok(out.into_bytes())
}

/// Encodes `value` as the message named `name` in `schema`.
pub fn to_message_named<T: Serialize + ?Sized>(
    schema: &Schema,
    name: &str,
    value: &T,
) -> Result<Vec<u8>, EncodeError> {
    let definition = schema
        .definition(name)
        .ok_or_else(|| EncodeError::Schema(format!("definition {name}")))?;
    to_message(schema, definition, value)
}

fn to_typed<T: Serialize + ?Sized>(
    schema: &Schema,
    ty: i32,
    is_array: bool,
    value: &T,
    out: &mut Encoder,
) -> Result<(), EncodeError> {
    let mut none = false;
    value.serialize(Ser {
        schema,
        ty,
        is_array,
        depth: 0,
        out,
        none: &mut none,
    })?;
    if none {
        return Err(EncodeError::Type(String::from("a value cannot be None")));
    }
    Ok(())
}

fn definition_at(schema: &Schema, ty: i32) -> Result<&Definition, EncodeError> {
    let at = usize::try_from(ty)
        .map_err(|_| EncodeError::Schema(format!("type {ty} does not exist")))?;
    schema
        .definitions
        .get(at)
        .ok_or_else(|| EncodeError::Schema(format!("type {ty} does not exist")))
}

struct Ser<'a> {
    schema: &'a Schema,
    ty: i32,
    is_array: bool,
    depth: u32,
    out: &'a mut Encoder,
    none: &'a mut bool,
}

impl<'a> Ser<'a> {
    fn scalar(&self, what: &str) -> Result<(), EncodeError> {
        if self.is_array {
            return Err(EncodeError::Type(format!(
                "expected an array, found {what}"
            )));
        }
        Ok(())
    }

    fn integer_signed(self, value: i64) -> Result<(), EncodeError> {
        self.scalar("an integer")?;
        match self.ty {
            INT => {
                let value = i32::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit int")))?;
                self.out.write_varint(value);
            }
            INT64 => self.out.write_varint64(value),
            BYTE => {
                let value = u8::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit byte")))?;
                self.out.write_byte(value);
            }
            UINT => {
                let value = u32::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit uint")))?;
                self.out.write_varuint(value);
            }
            UINT64 => {
                let value = u64::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit uint64")))?;
                self.out.write_varuint64(value);
            }
            _ => {
                return Err(EncodeError::Type(String::from(
                    "expected a signed integer, found a non-integer field",
                )));
            }
        }
        Ok(())
    }

    fn integer_unsigned(self, value: u64) -> Result<(), EncodeError> {
        self.scalar("an integer")?;
        match self.ty {
            INT => {
                let value = i32::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit int")))?;
                self.out.write_varint(value);
            }
            INT64 => {
                let value = i64::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit int64")))?;
                self.out.write_varint64(value);
            }
            BYTE => {
                let value = u8::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit byte")))?;
                self.out.write_byte(value);
            }
            UINT => {
                let value = u32::try_from(value)
                    .map_err(|_| EncodeError::Range(format!("{value} does not fit uint")))?;
                self.out.write_varuint(value);
            }
            UINT64 => self.out.write_varuint64(value),
            _ => {
                return Err(EncodeError::Type(String::from(
                    "expected an unsigned integer, found a non-integer field",
                )));
            }
        }
        Ok(())
    }

    fn enum_member(self, name: &str) -> Result<(), EncodeError> {
        self.scalar("an enum member")?;
        let definition = definition_at(self.schema, self.ty)?;
        if definition.kind != DefinitionKind::Enum {
            return Err(EncodeError::Type(format!(
                "expected a value of {}, not an enum member",
                definition.name
            )));
        }
        let member = definition
            .fields
            .iter()
            .find(|member| member.name == name)
            .ok_or_else(|| {
                EncodeError::Schema(format!("enum member {}::{name}", definition.name))
            })?;
        self.out.write_varuint(member.id);
        Ok(())
    }

    fn object(self) -> Result<ObjectSer<'a>, EncodeError>
    where
        Self: Sized,
    {
        let Self {
            schema,
            ty,
            is_array,
            depth,
            out,
            none: _,
        } = self;
        if is_array {
            return Err(EncodeError::Type(String::from(
                "expected an array, found a struct or message",
            )));
        }
        if ty < 0 {
            return Err(EncodeError::Type(String::from(
                "expected a struct or message, found a primitive",
            )));
        }
        let definition = definition_at(schema, ty)?;
        if definition.kind == DefinitionKind::Enum {
            return Err(EncodeError::Type(String::from(
                "expected a struct or message, found an enum",
            )));
        }
        if depth >= MAX_DEPTH {
            return Err(EncodeError::Depth);
        }
        Ok(ObjectSer {
            schema,
            definition: ty,
            is_struct: definition.kind == DefinitionKind::Struct,
            depth: depth + 1,
            out,
            entries: Vec::new(),
            pending_key: None,
        })
    }
}

impl<'a> ser::Serializer for Ser<'a> {
    type Ok = ();
    type Error = EncodeError;
    type SerializeSeq = SeqSer<'a>;
    type SerializeTuple = ser::Impossible<(), EncodeError>;
    type SerializeTupleStruct = ser::Impossible<(), EncodeError>;
    type SerializeTupleVariant = ser::Impossible<(), EncodeError>;
    type SerializeMap = ObjectSer<'a>;
    type SerializeStruct = ObjectSer<'a>;
    type SerializeStructVariant = ser::Impossible<(), EncodeError>;

    fn serialize_bool(self, value: bool) -> Result<(), EncodeError> {
        self.scalar("a bool")?;
        if self.ty != BOOL {
            return Err(EncodeError::Type(String::from("expected a non-bool field")));
        }
        self.out.write_bool(value);
        Ok(())
    }

    fn serialize_i8(self, value: i8) -> Result<(), EncodeError> {
        self.integer_signed(i64::from(value))
    }

    fn serialize_i16(self, value: i16) -> Result<(), EncodeError> {
        self.integer_signed(i64::from(value))
    }

    fn serialize_i32(self, value: i32) -> Result<(), EncodeError> {
        self.integer_signed(i64::from(value))
    }

    fn serialize_i64(self, value: i64) -> Result<(), EncodeError> {
        self.integer_signed(value)
    }

    fn serialize_i128(self, value: i128) -> Result<(), EncodeError> {
        let value = i64::try_from(value)
            .map_err(|_| EncodeError::Range(format!("{value} does not fit a Kiwi integer")))?;
        self.integer_signed(value)
    }

    fn serialize_u8(self, value: u8) -> Result<(), EncodeError> {
        self.integer_unsigned(u64::from(value))
    }

    fn serialize_u16(self, value: u16) -> Result<(), EncodeError> {
        self.integer_unsigned(u64::from(value))
    }

    fn serialize_u32(self, value: u32) -> Result<(), EncodeError> {
        self.integer_unsigned(u64::from(value))
    }

    fn serialize_u64(self, value: u64) -> Result<(), EncodeError> {
        self.integer_unsigned(value)
    }

    fn serialize_u128(self, value: u128) -> Result<(), EncodeError> {
        let value = u64::try_from(value)
            .map_err(|_| EncodeError::Range(format!("{value} does not fit a Kiwi integer")))?;
        self.integer_unsigned(value)
    }

    fn serialize_f32(self, value: f32) -> Result<(), EncodeError> {
        self.serialize_f64(f64::from(value))
    }

    fn serialize_f64(self, value: f64) -> Result<(), EncodeError> {
        self.scalar("a float")?;
        if self.ty != FLOAT {
            return Err(EncodeError::Type(String::from(
                "expected a non-float field",
            )));
        }
        // Kiwi floats are 32-bit, and Figma stores the nearest `f32` for every `f64` value.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Kiwi's float type is 32-bit"
        )]
        let value = value as f32;
        self.out.write_float(value);
        Ok(())
    }

    fn serialize_char(self, value: char) -> Result<(), EncodeError> {
        let mut buffer = [0u8; 4];
        self.serialize_str(value.encode_utf8(&mut buffer))
    }

    fn serialize_str(self, value: &str) -> Result<(), EncodeError> {
        if self.is_array {
            return Err(EncodeError::Type(String::from(
                "expected an array, found a string",
            )));
        }
        if self.ty == STRING {
            return self.out.write_string(value);
        }
        self.enum_member(value)
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<(), EncodeError> {
        if !self.is_array || self.ty != BYTE {
            return Err(EncodeError::Type(String::from("expected a byte array")));
        }
        self.out.write_byte_array(value)
    }

    fn serialize_none(self) -> Result<(), EncodeError> {
        *self.none = true;
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), EncodeError> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), EncodeError> {
        Err(EncodeError::Type(String::from("Kiwi has no unit value")))
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), EncodeError> {
        Err(EncodeError::Type(String::from("Kiwi has no unit struct")))
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<(), EncodeError> {
        self.enum_member(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), EncodeError> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), EncodeError> {
        // The generated model's `Unlisted` member carries the enum member name as a string.
        if variant == "Unlisted" {
            let name = value.serialize(TextSerializer)?;
            return self.enum_member(&name);
        }
        Err(EncodeError::Type(format!(
            "Kiwi enum variants hold no value: {variant}"
        )))
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<SeqSer<'a>, EncodeError> {
        if !self.is_array {
            return Err(EncodeError::Type(String::from("expected a single value")));
        }
        Ok(SeqSer {
            schema: self.schema,
            ty: self.ty,
            depth: self.depth,
            out: self.out,
            buffer: Encoder::new(),
            count: 0,
        })
    }

    fn serialize_tuple(self, _len: usize) -> Result<ser::Impossible<(), EncodeError>, EncodeError> {
        Err(EncodeError::Type(String::from("Kiwi has no tuple value")))
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<ser::Impossible<(), EncodeError>, EncodeError> {
        Err(EncodeError::Type(String::from("Kiwi has no tuple struct")))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<ser::Impossible<(), EncodeError>, EncodeError> {
        Err(EncodeError::Type(String::from(
            "Kiwi enum variants hold no tuple",
        )))
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<ObjectSer<'a>, EncodeError> {
        self.object()
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<ObjectSer<'a>, EncodeError> {
        self.object()
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<ser::Impossible<(), EncodeError>, EncodeError> {
        Err(EncodeError::Type(String::from(
            "Kiwi enum variants hold no struct",
        )))
    }

    fn collect_str<T: fmt::Display + ?Sized>(self, value: &T) -> Result<(), EncodeError> {
        self.serialize_str(&value.to_string())
    }
}

struct SeqSer<'a> {
    schema: &'a Schema,
    ty: i32,
    depth: u32,
    out: &'a mut Encoder,
    buffer: Encoder,
    count: usize,
}

impl SerializeSeq for SeqSer<'_> {
    type Ok = ();
    type Error = EncodeError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), EncodeError> {
        let mut none = false;
        value.serialize(Ser {
            schema: self.schema,
            ty: self.ty,
            is_array: false,
            depth: self.depth,
            out: &mut self.buffer,
            none: &mut none,
        })?;
        if none {
            return Err(EncodeError::Type(String::from(
                "an array element cannot be None",
            )));
        }
        self.count += 1;
        Ok(())
    }

    fn end(self) -> Result<(), EncodeError> {
        self.out.write_length(self.count)?;
        self.out.write_raw(self.buffer.as_slice());
        Ok(())
    }
}

struct ObjectSer<'a> {
    schema: &'a Schema,
    definition: i32,
    is_struct: bool,
    depth: u32,
    out: &'a mut Encoder,
    entries: Vec<(usize, Vec<u8>)>,
    pending_key: Option<String>,
}

impl ObjectSer<'_> {
    fn entry<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) -> Result<(), EncodeError> {
        let schema = self.schema;
        let definition = &schema.definitions[usize::try_from(self.definition)
            .map_err(|_| EncodeError::Schema(String::from("message definition")))?];
        let index = definition
            .fields
            .iter()
            .position(|field| field.name == key)
            .ok_or_else(|| EncodeError::Schema(format!("{}::{key}", definition.name)))?;
        let field = &definition.fields[index];
        let mut scratch = Encoder::new();
        let mut none = false;
        value.serialize(Ser {
            schema,
            ty: field.ty,
            is_array: field.is_array,
            depth: self.depth,
            out: &mut scratch,
            none: &mut none,
        })?;
        if none {
            if self.is_struct {
                return Err(EncodeError::MissingField(format!(
                    "{}::{key}",
                    definition.name
                )));
            }
            return Ok(());
        }
        self.entries.push((index, scratch.into_bytes()));
        Ok(())
    }

    fn finish(self) -> Result<(), EncodeError> {
        let definition_index = usize::try_from(self.definition)
            .map_err(|_| EncodeError::Schema(String::from("message definition")))?;
        let definition = &self.schema.definitions[definition_index];
        let mut entries = self.entries;
        entries.sort_by_key(|(index, _)| *index);
        if entries.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(EncodeError::Type(format!(
                "{} sets a field twice",
                definition.name
            )));
        }
        if self.is_struct {
            if entries.len() != definition.fields.len() {
                let missing = definition
                    .fields
                    .iter()
                    .enumerate()
                    .find(|(index, _)| entries.iter().all(|(seen, _)| seen != index))
                    .map_or("a field", |(_, field)| field.name.as_str());
                return Err(EncodeError::MissingField(format!(
                    "{}::{missing}",
                    definition.name
                )));
            }
            for (_, bytes) in &entries {
                self.out.write_raw(bytes);
            }
        } else {
            for (index, bytes) in &entries {
                let field = &definition.fields[*index];
                self.out.write_varuint(field.id);
                self.out.write_raw(bytes);
            }
            self.out.write_varuint(0);
        }
        Ok(())
    }
}

impl SerializeMap for ObjectSer<'_> {
    type Ok = ();
    type Error = EncodeError;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), EncodeError> {
        self.pending_key = Some(key.serialize(TextSerializer)?);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), EncodeError> {
        let key = self
            .pending_key
            .take()
            .ok_or_else(|| EncodeError::Type(String::from("map value without a key")))?;
        self.entry(&key, value)
    }

    fn serialize_entry<K: Serialize + ?Sized, V: Serialize + ?Sized>(
        &mut self,
        key: &K,
        value: &V,
    ) -> Result<(), EncodeError> {
        let key = key.serialize(TextSerializer)?;
        self.entry(&key, value)
    }

    fn end(self) -> Result<(), EncodeError> {
        self.finish()
    }
}

impl SerializeStruct for ObjectSer<'_> {
    type Ok = ();
    type Error = EncodeError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), EncodeError> {
        self.entry(key, value)
    }

    fn end(self) -> Result<(), EncodeError> {
        self.finish()
    }
}

/// Captures a map key or an enum member name.
struct TextSerializer;

impl ser::Serializer for TextSerializer {
    type Ok = String;
    type Error = EncodeError;
    type SerializeSeq = ser::Impossible<String, EncodeError>;
    type SerializeTuple = ser::Impossible<String, EncodeError>;
    type SerializeTupleStruct = ser::Impossible<String, EncodeError>;
    type SerializeTupleVariant = ser::Impossible<String, EncodeError>;
    type SerializeMap = ser::Impossible<String, EncodeError>;
    type SerializeStruct = ser::Impossible<String, EncodeError>;
    type SerializeStructVariant = ser::Impossible<String, EncodeError>;

    fn serialize_str(self, value: &str) -> Result<String, EncodeError> {
        Ok(value.to_owned())
    }

    fn serialize_bool(self, _value: bool) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_i8(self, _value: i8) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_i16(self, _value: i16) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_i32(self, _value: i32) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_i64(self, _value: i64) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_u8(self, _value: u8) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_u16(self, _value: u16) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_u32(self, _value: u32) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_u64(self, _value: u64) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_f32(self, _value: f32) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_f64(self, _value: f64) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_char(self, value: char) -> Result<String, EncodeError> {
        Ok(value.to_string())
    }

    fn serialize_bytes(self, _value: &[u8]) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_none(self) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<String, EncodeError> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<String, EncodeError> {
        Ok(variant.to_owned())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<String, EncodeError> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTuple, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTuple, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_i128(self, _value: i128) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn serialize_u128(self, _value: u128) -> Result<String, EncodeError> {
        Err(EncodeError::Type(String::from("expected a string")))
    }

    fn collect_str<T: fmt::Display + ?Sized>(self, value: &T) -> Result<String, EncodeError> {
        Ok(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};

    use super::*;
    use crate::kiwi::from_message;

    #[derive(Debug, Deserialize, Serialize, PartialEq)]
    enum Kind {
        A,
        B,
    }

    #[derive(Debug, Deserialize, Serialize, PartialEq)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
    #[serde(default)]
    struct Message {
        #[serde(skip_serializing_if = "Option::is_none")]
        k: Option<Kind>,
        #[serde(skip_serializing_if = "Option::is_none")]
        p: Option<Point>,
        #[serde(skip_serializing_if = "Option::is_none")]
        n: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        l: Option<Vec<u32>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        d: Option<serde_bytes::ByteBuf>,
    }

    /// enum K { A = 0; B = 1; } struct P { float x; float y; }
    /// message M { K k = 1; P p = 2; uint[] l = 3; string n = 4; byte[] d = 5; }
    fn schema() -> Schema {
        Schema::parse(&[
            3, b'K', 0, 0, 2, b'A', 0, 0, 0, 0, b'B', 0, 0, 0, 1, //
            b'P', 0, 1, 2, b'x', 0, 9, 0, 0, b'y', 0, 9, 0, 0, //
            b'M', 0, 2, 5, b'k', 0, 0, 0, 1, b'p', 0, 2, 0, 2, b'l', 0, 7, 1, 3, //
            b'n', 0, 11, 0, 4, b'd', 0, 3, 1, 5,
        ])
        .unwrap()
    }

    #[test]
    fn round_trips_typed_values_through_kiwi() {
        let schema = schema();
        let message = Message {
            k: Some(Kind::B),
            p: Some(Point { x: 1.0, y: 0.0 }),
            n: Some(String::from("hi")),
            l: Some(vec![7, 8]),
            d: Some(serde_bytes::ByteBuf::from(vec![9, 9])),
        };
        let bytes = to_message_named(&schema, "M", &message).unwrap();
        let decoded: Message = from_message(&schema, &bytes, 0, 2).unwrap();
        assert_eq!(decoded, message);
        assert_eq!(to_message(&schema, 2, &decoded).unwrap(), bytes);
        // The same wire bytes as the hand-written test in kiwi/de.rs.
        let expected = {
            let mut expected = vec![1, 1, 2];
            expected.extend(1.0f32.to_bits().rotate_left(9).to_le_bytes());
            expected.push(0);
            expected.extend([3, 2, 7, 8, 4, b'h', b'i', 0, 5, 2, 9, 9, 0]);
            expected
        };
        assert_eq!(bytes, expected);
    }

    #[test]
    fn leaves_out_none_fields_and_rejects_missing_struct_fields() {
        let schema = schema();
        let empty = Message::default();
        assert_eq!(to_message_named(&schema, "M", &empty).unwrap(), [0]);
        #[derive(Serialize)]
        struct EmptyPoint {}
        #[derive(Serialize)]
        struct WithPoint {
            p: EmptyPoint,
        }
        assert_eq!(
            to_message_named(&schema, "M", &WithPoint { p: EmptyPoint {} }),
            Err(EncodeError::MissingField(String::from("P::x")))
        );
    }

    #[test]
    fn reports_wrong_types_ranges_and_unknown_fields() {
        let schema = schema();
        #[derive(Serialize)]
        struct Wrong {
            n: u32,
        }
        assert_eq!(
            to_message_named(&schema, "M", &Wrong { n: 1 }),
            Err(EncodeError::Type(String::from(
                "expected an unsigned integer, found a non-integer field"
            )))
        );
        #[derive(Serialize)]
        struct Unknown {
            missing: u32,
        }
        assert!(matches!(
            to_message_named(&schema, "M", &Unknown { missing: 1 }),
            Err(EncodeError::Schema(_))
        ));
        let raw = Message {
            l: Some(vec![u32::MAX]),
            ..Message::default()
        };
        let bytes = to_message_named(&schema, "M", &raw).unwrap();
        let decoded: Message = from_message(&schema, &bytes, 0, 2).unwrap();
        assert_eq!(decoded.l, Some(vec![u32::MAX]));
    }
}
