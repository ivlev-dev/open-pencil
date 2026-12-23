//! The canvas a `.fig` file holds: a zip archive with a `canvas.fig` entry, or a bare canvas as
//! older files are. A canvas is an 8-byte header naming what it is for, a version, and
//! length-prefixed chunks: the Kiwi schema, deflated, then the message, Zstandard or deflated.
//! Follows `parseFigBuffer` in `packages/fig/src/archive/index.ts`.

use core::fmt;
use std::io::{ErrorKind, Read};

use crate::Error;
use crate::kiwi::EncodeError;
use crate::limits::{Budget, Limits};

/// The Kiwi version Figma's own saves carry when a document has no version of its own.
pub const FIG_KIWI_DEFAULT_VERSION: u32 = 101;

/// The Zstandard level Figma itself saves with.
pub const FIG_ZSTD_DEFAULT_LEVEL: i32 = 3;

/// What a canvas is for, by its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Design,
    Board,
    Slides,
}

impl Kind {
    pub(crate) fn of(bytes: &[u8]) -> Option<Self> {
        match bytes.get(..8)? {
            b"fig-kiwi" => Some(Self::Design),
            b"fig-jam." => Some(Self::Board),
            b"fig-deck" => Some(Self::Slides),
            _ => None,
        }
    }

    /// The eight-byte header a canvas of this kind starts with.
    pub const fn header(self) -> &'static [u8; 8] {
        match self {
            Self::Design => b"fig-kiwi",
            Self::Board => b"fig-jam.",
            Self::Slides => b"fig-deck",
        }
    }
}

/// How a written canvas compresses its Kiwi message chunk. Figma accepts both Zstandard and raw
/// deflate; Zstandard at level 3 is what Figma itself saves with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    /// Zstandard at level 3, with the frame's decompressed size declared.
    #[default]
    Zstd,
    /// Zstandard at an explicit level the encoder accepts (`-7..=4`), with declared size.
    ZstdLevel(i32),
    /// Raw deflate, as older writers and the clipboard fallback use.
    Deflate,
}

impl Compression {
    fn zstd_level(self) -> Option<i32> {
        match self {
            Self::Zstd => Some(FIG_ZSTD_DEFAULT_LEVEL),
            Self::ZstdLevel(level) => Some(level),
            Self::Deflate => None,
        }
    }
}

/// Why a document, canvas, or archive could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// A Kiwi value does not fit its schema.
    Encode(EncodeError),
    /// Zstandard or deflate failed, or a compression level is not supported.
    Compression(String),
    /// The zip archive could not be written, or an entry name is not safe to store.
    Archive(String),
    /// A chunk, count, or archive name is larger than the format holds.
    TooLarge,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encode(error) => write!(f, "{error}"),
            Self::Compression(message) => write!(f, "compression failed: {message}"),
            Self::Archive(message) => write!(f, "the zip archive could not be written: {message}"),
            Self::TooLarge => f.write_str("the encoded document is larger than the format accepts"),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<EncodeError> for WriteError {
    fn from(error: EncodeError) -> Self {
        Self::Encode(error)
    }
}

/// A canvas with its chunks decompressed.
pub struct Canvas {
    pub kind: Kind,
    pub version: u32,
    /// The binary Kiwi schema.
    pub schema: Vec<u8>,
    /// The Kiwi message: every record of the document.
    pub message: Vec<u8>,
}

/// Opens a `.fig` file, zipped or bare, with default limits.
pub fn read_canvas(file: &[u8]) -> Result<Canvas, Error> {
    read_canvas_with_limits(file, &Limits::default())
}

/// Opens a `.fig` file, zipped or bare, enforcing `limits` before and during decompression.
pub fn read_canvas_with_limits(file: &[u8], limits: &Limits) -> Result<Canvas, Error> {
    let mut budget = Budget::new(limits);
    if Kind::of(file).is_some() {
        return parse_canvas(file, limits, &mut budget);
    }
    let canvas_bytes = canvas_entry(file, limits, &mut budget)?;
    parse_canvas(&canvas_bytes, limits, &mut budget)
}

fn parse_canvas(bytes: &[u8], limits: &Limits, budget: &mut Budget<'_>) -> Result<Canvas, Error> {
    let kind = Kind::of(bytes).ok_or(Error::NotFig)?;
    let version = read_u32(bytes, 8)?;
    let mut schema = None;
    let mut message = None;
    let mut at = 12usize;
    let mut index = 0usize;
    while at < bytes.len() && index < 2 {
        let length = usize::try_from(read_u32(bytes, at)?).map_err(|_| Error::TooLarge)?;
        let start = at.checked_add(4).ok_or(Error::Truncated)?;
        let end = start
            .checked_add(length)
            .filter(|&end| end <= bytes.len())
            .ok_or(Error::Truncated)?;
        match index {
            0 => schema = Some(&bytes[start..end]),
            1 => message = Some(&bytes[start..end]),
            _ => {}
        }
        index += 1;
        at = end;
    }
    let (Some(schema_chunk), Some(message_chunk)) = (schema, message) else {
        return Err(Error::Truncated);
    };
    Ok(Canvas {
        kind,
        version,
        schema: inflate_schema_within(schema_chunk, limits, budget)?,
        message: decompress_message_within(message_chunk, limits, budget)?,
    })
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, Error> {
    let end = at.checked_add(4).ok_or(Error::Truncated)?;
    let word = bytes.get(at..end).ok_or(Error::Truncated)?;
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

pub(crate) const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

/// The most a chunk may decompress to: the index addresses the message with 32-bit offsets, and
/// a damaged or hostile chunk must not grow its output until allocation fails.
pub(crate) const MAX_DECOMPRESSED: usize = u32::MAX as usize;

const DECODE_CHUNK_BYTES: usize = 64 * 1024;

pub(crate) fn inflate_schema_within(
    chunk: &[u8],
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Vec<u8>, Error> {
    let limit = budget.allowed(limits.max_schema_bytes.min(MAX_DECOMPRESSED));
    let output = inflate_within(chunk, limit)?;
    budget.charge(output.len())?;
    Ok(output)
}

pub(crate) fn decompress_message_within(
    chunk: &[u8],
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Vec<u8>, Error> {
    let limit = budget.allowed(limits.max_message_bytes.min(MAX_DECOMPRESSED));
    let output = if chunk.starts_with(&ZSTD_MAGIC) {
        decode_within(chunk, limit)?
    } else {
        inflate_within(chunk, limit)?
    };
    budget.charge(output.len())?;
    Ok(output)
}

fn check_zstd_declared(chunk: &[u8], limit: usize) -> Result<(), Error> {
    let mut at = 0usize;
    let mut declared = 0u64;
    let max = u64::try_from(limit).map_err(|_| Error::TooLarge)?;
    while at < chunk.len() {
        let rest = chunk.get(at..).ok_or(Error::Truncated)?;
        let size =
            zrip_core::frame::find_frame_compressed_size(rest).map_err(|_| Error::Decompress)?;
        if size == 0 {
            return Err(Error::Decompress);
        }
        let prefix = rest.get(..4).ok_or(Error::Decompress)?;
        let magic = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]);
        if magic == zrip_core::frame::ZSTD_MAGIC {
            let header = zrip_core::frame::header::parse_frame_header(rest)
                .map_err(|_| Error::Decompress)?;
            if let Some(content_size) = header.frame_content_size {
                declared = declared.checked_add(content_size).ok_or(Error::TooLarge)?;
                if declared > max {
                    return Err(Error::TooLarge);
                }
            }
        }
        at = at.checked_add(size).ok_or(Error::TooLarge)?;
    }
    Ok(())
}

/// Every Zstandard frame in the chunk, in order, up to `limit` bytes in all.
fn decode_within(chunk: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    check_zstd_declared(chunk, limit)?;
    let mut decoder = zrip_decode::streaming::FrameDecoder::with_limit(chunk, limit);
    let mut output = Vec::new();
    let mut buffer = [0u8; DECODE_CHUNK_BYTES];
    loop {
        match decoder.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let next = output.len().checked_add(read).ok_or(Error::TooLarge)?;
                if next > limit {
                    return Err(Error::TooLarge);
                }
                if output.capacity() < next {
                    let doubled = output.capacity().saturating_mul(2).max(next);
                    let target = doubled.min(limit);
                    output
                        .try_reserve_exact(target.saturating_sub(output.len()))
                        .map_err(|_| Error::TooLarge)?;
                }
                output.extend_from_slice(&buffer[..read]);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => {
                let limit_hit = error
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<zrip_core::DecompressError>())
                    .is_some_and(|inner| {
                        matches!(inner, zrip_core::DecompressError::OutputTooSmall)
                    });
                return Err(if limit_hit {
                    Error::TooLarge
                } else {
                    Error::Decompress
                });
            }
        }
    }
    Ok(output)
}

/// Raw deflate, without a zlib header.
pub(crate) fn inflate_within(chunk: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    use miniz_oxide::inflate::TINFLStatus;
    miniz_oxide::inflate::decompress_to_vec_with_limit(chunk, limit).map_err(|error| {
        if error.status == TINFLStatus::HasMoreOutput {
            Error::TooLarge
        } else {
            Error::Decompress
        }
    })
}

/// Compresses `data` as raw deflate, without a zlib header, for a schema or zip entry chunk.
pub fn deflate_raw(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec(data, 6)
}

/// Compresses a Kiwi message chunk with `compression`.
pub fn compress_message(data: &[u8], compression: Compression) -> Result<Vec<u8>, WriteError> {
    if data.len() > MAX_DECOMPRESSED {
        return Err(WriteError::TooLarge);
    }
    match compression.zstd_level() {
        Some(level) => zrip_encode::compress(data, level)
            .map_err(|error| WriteError::Compression(format!("{error}"))),
        None => Ok(deflate_raw(data)),
    }
}

/// Builds a `fig-kiwi` canvas of `kind`: an eight-byte header, the Kiwi version, the deflated
/// schema chunk, and the message chunk compressed with `compression`.
pub fn write_canvas(
    kind: Kind,
    version: u32,
    schema_deflated: &[u8],
    message: &[u8],
    compression: Compression,
) -> Result<Vec<u8>, WriteError> {
    let message_chunk = compress_message(message, compression)?;
    let schema_length = u32::try_from(schema_deflated.len()).map_err(|_| WriteError::TooLarge)?;
    let message_length = u32::try_from(message_chunk.len()).map_err(|_| WriteError::TooLarge)?;
    let capacity = 12usize
        .checked_add(4)
        .and_then(|size| size.checked_add(schema_deflated.len()))
        .and_then(|size| size.checked_add(4))
        .and_then(|size| size.checked_add(message_chunk.len()))
        .ok_or(WriteError::TooLarge)?;
    let mut out = Vec::with_capacity(capacity);
    out.extend_from_slice(kind.header());
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&schema_length.to_le_bytes());
    out.extend_from_slice(schema_deflated);
    out.extend_from_slice(&message_length.to_le_bytes());
    out.extend_from_slice(&message_chunk);
    Ok(out)
}

/// The archive entry that holds the canvas: `canvas.fig`, or `canvas` in older files, or else the
/// largest entry that is not an image or JSON.
fn canvas_entry(file: &[u8], limits: &Limits, budget: &mut Budget<'_>) -> Result<Vec<u8>, Error> {
    let (archive, entries) = crate::zip::collect_entries(file, limits)?;
    let chosen = crate::zip::choose_canvas(&entries).ok_or(Error::NoCanvas)?;
    crate::zip::entry_bytes(&archive, &entries[chosen], limits.max_canvas_bytes, budget)
}

pub(crate) fn is_likely_asset(name: &[u8]) -> bool {
    let lower = name.to_ascii_lowercase();
    [b".png".as_slice(), b".jpg", b".json"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(byte: u8, length: usize) -> Vec<u8> {
        zrip_encode::compress(&vec![byte; length], 1).unwrap()
    }

    #[test]
    fn decodes_every_frame_of_a_chunk_in_order() {
        let chunk = [frame(b'a', 600), frame(b'b', 600)].concat();
        let message = decode_within(&chunk, 1200).unwrap();
        assert_eq!(message, [vec![b'a'; 600], vec![b'b'; 600]].concat());
    }

    #[test]
    fn refuses_frames_that_decode_past_the_limit() {
        assert_eq!(
            decode_within(&frame(b'a', 1201), 1200),
            Err(Error::TooLarge)
        );
        let chunk = [frame(b'a', 600), frame(b'b', 601)].concat();
        assert_eq!(decode_within(&chunk, 1200), Err(Error::TooLarge));
    }

    #[test]
    fn refuses_a_damaged_frame() {
        let mut chunk = frame(b'a', 600);
        chunk.truncate(chunk.len() - 4);
        assert_eq!(decode_within(&chunk, 1200), Err(Error::Decompress));
    }
}

#[cfg(test)]
mod write_tests {
    use super::*;

    #[test]
    fn writes_every_kind_and_compression_for_the_reader() {
        let schema = b"\x00";
        let schema_deflated = deflate_raw(schema);
        let message = b"the quick brown fox jumps over the lazy dog";
        for kind in [Kind::Design, Kind::Board, Kind::Slides] {
            for compression in [
                Compression::Zstd,
                Compression::ZstdLevel(1),
                Compression::Deflate,
            ] {
                let canvas =
                    write_canvas(kind, 101, &schema_deflated, message, compression).unwrap();
                assert_eq!(&canvas[..8], kind.header());
                assert_eq!(
                    canvas,
                    write_canvas(kind, 101, &schema_deflated, message, compression).unwrap()
                );
                let read = read_canvas(&canvas).unwrap();
                assert_eq!(read.kind, kind);
                assert_eq!(read.version, 101);
                assert_eq!(read.schema, schema);
                assert_eq!(read.message, message);
            }
        }
    }

    #[test]
    fn refuses_unsupported_zstd_levels() {
        assert!(matches!(
            compress_message(b"data", Compression::ZstdLevel(99)),
            Err(WriteError::Compression(_))
        ));
    }
}
