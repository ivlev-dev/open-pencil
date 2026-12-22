//! Kiwi encoding primitives and binary schema output, the counterpart of the decoder in
//! `kiwi.rs` and `kiwi/de.rs`. The wire format follows `ByteBuffer` and `encodeBinarySchema` in
//! `packages/kiwi/src/schema-runtime/`.

use core::fmt;

use serde::ser;

use super::{DefinitionKind, Schema};

/// Why a value could not be encoded as Kiwi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// The schema lacks a definition or field the value names.
    Schema(String),
    /// A value does not have the shape or type its schema field names.
    Type(String),
    /// A struct value leaves out a field its schema requires.
    MissingField(String),
    /// A message field id the schema definition does not declare.
    UnknownField(u32),
    /// Kiwi strings are NUL-terminated and cannot hold a NUL.
    NullCharacter,
    /// A number is outside the range its Kiwi type accepts.
    Range(String),
    /// A value nests past the reader's depth limit.
    Depth,
    /// An encoded length or chunk does not fit Kiwi's 32-bit sizes.
    TooLarge,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Schema(message) => write!(f, "the schema lacks {message}"),
            Self::Type(message) => write!(f, "a value does not match its schema: {message}"),
            Self::MissingField(name) => write!(f, "a struct field is missing: {name}"),
            Self::UnknownField(id) => write!(f, "the schema has no message field {id}"),
            Self::NullCharacter => f.write_str("a Kiwi string cannot hold a NUL"),
            Self::Range(message) => write!(f, "a value is outside its Kiwi range: {message}"),
            Self::Depth => f.write_str("the message is nested too deeply"),
            Self::TooLarge => f.write_str("the encoded value is larger than Kiwi accepts"),
        }
    }
}

impl std::error::Error for EncodeError {}

impl ser::Error for EncodeError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Type(message.to_string())
    }
}

/// A buffer that writes Kiwi's binary encoding.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Encoder {
    bytes: Vec<u8>,
}

impl Encoder {
    pub const fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(capacity),
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn write_byte(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn write_bool(&mut self, value: bool) {
        self.bytes.push(u8::from(value));
    }

    /// Kiwi's unsigned variable-length integer, seven bits per byte, little-endian groups.
    pub fn write_varuint(&mut self, mut value: u32) {
        loop {
            let byte = u8::try_from(value & 0x7f).unwrap_or(0);
            value >>= 7;
            if value == 0 {
                self.bytes.push(byte);
                return;
            }
            self.bytes.push(byte | 0x80);
        }
    }

    /// Kiwi's signed variable-length integer: a zigzag-encoded `i32`.
    pub fn write_varint(&mut self, value: i32) {
        self.write_varuint(((value << 1) ^ (value >> 31)).cast_unsigned());
    }

    /// Kiwi's unsigned 64-bit integer: eight seven-bit bytes and a final full byte.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "after eight shifts the remaining value fits one byte"
    )]
    pub fn write_varuint64(&mut self, mut value: u64) {
        for _ in 0..8 {
            if value <= 0x7f {
                self.bytes.push(value as u8);
                return;
            }
            self.bytes.push((value & 0x7f) as u8 | 0x80);
            value >>= 7;
        }
        self.bytes.push(value as u8);
    }

    /// Kiwi's signed 64-bit integer: a zigzag-encoded `u64`.
    pub fn write_varint64(&mut self, value: i64) {
        self.write_varuint64(((value << 1) ^ (value >> 63)).cast_unsigned());
    }

    /// Kiwi's float: one zero byte for zero and denormals, else four bytes with the exponent
    /// moved to the leading byte.
    pub fn write_float(&mut self, value: f32) {
        let rotated = value.to_bits().rotate_left(9);
        if rotated & 0xff == 0 {
            self.bytes.push(0);
            return;
        }
        self.bytes.extend_from_slice(&rotated.to_le_bytes());
    }

    /// A NUL-terminated UTF-8 string.
    pub fn write_string(&mut self, value: &str) -> Result<(), EncodeError> {
        if value.as_bytes().contains(&0) {
            return Err(EncodeError::NullCharacter);
        }
        self.bytes.extend_from_slice(value.as_bytes());
        self.bytes.push(0);
        Ok(())
    }

    /// A `byte[]`: its length as a varuint followed by the bytes.
    pub fn write_byte_array(&mut self, value: &[u8]) -> Result<(), EncodeError> {
        let length = u32::try_from(value.len()).map_err(|_| EncodeError::TooLarge)?;
        self.write_varuint(length);
        self.bytes.extend_from_slice(value);
        Ok(())
    }

    /// Appends already-encoded bytes, as a nested field value.
    pub fn write_raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// Writes `length` as a varuint, failing past the 32-bit count Kiwi arrays hold.
    pub(crate) fn write_length(&mut self, length: usize) -> Result<(), EncodeError> {
        let length = u32::try_from(length).map_err(|_| EncodeError::TooLarge)?;
        self.write_varuint(length);
        Ok(())
    }
}

impl Schema {
    /// Encodes this schema as the binary Kiwi schema a `.fig` container stores, compressed with
    /// raw deflate apart from this encoding.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut out = Encoder::new();
        out.write_length(self.definitions.len())?;
        for definition in &self.definitions {
            out.write_string(&definition.name)?;
            out.write_byte(match definition.kind {
                DefinitionKind::Enum => 0,
                DefinitionKind::Struct => 1,
                DefinitionKind::Message => 2,
            });
            out.write_length(definition.fields.len())?;
            for field in &definition.fields {
                out.write_string(&field.name)?;
                // Enum members carry no type; Figma writes zero and the decoder ignores it.
                let ty = if definition.kind == DefinitionKind::Enum {
                    0
                } else {
                    field.ty
                };
                out.write_varint(ty);
                out.write_byte(u8::from(field.is_array));
                out.write_varuint(field.id);
            }
        }
        Ok(out.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kiwi::{
        BOOL, BYTE, DefinitionKind, FLOAT, INT, INT64, Malformed, Reader, STRING, UINT, UINT64,
    };

    #[test]
    fn writes_the_same_wire_values_the_reader_reads() {
        let mut out = Encoder::new();
        out.write_varuint(150);
        out.write_varint(-2);
        out.write_varint(2);
        assert_eq!(out.as_slice(), [0x96, 0x01, 0x03, 0x04]);
        let mut reader = Reader::new(out.as_slice());
        assert_eq!(reader.varuint(), Ok(150));
        assert_eq!(reader.varint(), Ok(-2));
        assert_eq!(reader.varint(), Ok(2));

        let mut out = Encoder::new();
        out.write_varint(i32::MIN);
        assert_eq!(out.as_slice(), [0xff, 0xff, 0xff, 0xff, 0x0f]);
        assert_eq!(Reader::new(out.as_slice()).varint(), Ok(i32::MIN));

        let mut out = Encoder::new();
        out.write_varuint64(u64::MAX);
        assert_eq!(out.as_slice().len(), 9);
        let mut reader = Reader::new(out.as_slice());
        assert_eq!(reader.varuint64(), Ok(u64::MAX));
        assert_eq!(reader.position, 9);

        let mut out = Encoder::new();
        out.write_varint64(i64::MIN);
        assert_eq!(Reader::new(out.as_slice()).varint64(), Ok(i64::MIN));
        let mut out = Encoder::new();
        out.write_varint64(-1);
        assert_eq!(Reader::new(out.as_slice()).varint64(), Ok(-1));
    }

    #[test]
    fn writes_floats_with_the_exponent_first() {
        let mut out = Encoder::new();
        out.write_float(1.0);
        let expected = 0x3f80_0000u32.rotate_left(9).to_le_bytes();
        assert_eq!(out.as_slice(), expected);
        assert_eq!(Reader::new(out.as_slice()).float(), Ok(1.0));

        let mut out = Encoder::new();
        out.write_float(0.0);
        out.write_float(-0.0);
        assert_eq!(out.as_slice(), [0, 0]);
        assert_eq!(Reader::new(out.as_slice()).float(), Ok(0.0));
        assert_eq!(Reader::new(&[0]).float(), Ok(0.0));

        let mut out = Encoder::new();
        out.write_float(-2.5);
        assert_eq!(Reader::new(out.as_slice()).float(), Ok(-2.5));
    }

    #[test]
    fn writes_strings_and_byte_arrays() {
        let mut out = Encoder::new();
        out.write_string("hi").unwrap();
        out.write_byte_array(&[5, 6]).unwrap();
        let mut reader = Reader::new(out.as_slice());
        let span = reader.span().unwrap();
        assert_eq!(&out.as_slice()[span.range()], b"hi");
        assert_eq!(reader.varuint(), Ok(2));
        assert_eq!(reader.byte(), Ok(5));
        assert_eq!(reader.byte(), Ok(6));
        assert_eq!(
            Encoder::new().write_string("a\0b"),
            Err(EncodeError::NullCharacter)
        );
    }

    #[test]
    fn encodes_schema_bytes_back_to_the_same_bytes() {
        // enum E { A = 0; B = 1; } struct P { float x; float y; } message M { E k = 1; }
        let bytes = [
            3, b'E', 0, 0, 2, b'A', 0, 0, 0, 0, b'B', 0, 0, 0, 1, //
            b'P', 0, 1, 2, b'x', 0, 9, 0, 0, b'y', 0, 9, 0, 0, //
            b'M', 0, 2, 1, b'k', 0, 0, 0, 1,
        ];
        let schema = Schema::parse(&bytes).unwrap();
        assert_eq!(schema.encode().unwrap(), bytes);
        let reparsed = Schema::parse(&schema.encode().unwrap()).unwrap();
        assert_eq!(reparsed.definitions.len(), schema.definitions.len());
        assert_eq!(schema.definitions[0].kind, DefinitionKind::Enum);
        assert_eq!(schema.definitions[0].fields[1].id, 1);
        // The primitive constants and the schema's field types agree.
        assert_eq!(
            (BOOL, BYTE, INT, UINT, FLOAT, STRING, INT64, UINT64),
            (-1, -2, -3, -4, -5, -6, -7, -8)
        );
    }

    #[test]
    fn refuses_a_definition_out_of_range() {
        let schema = Schema::parse(&[0]).unwrap();
        let mut reader = Reader::new(&[0]);
        assert_eq!(reader.skip(&schema, 1), Err(Malformed));
    }
}
