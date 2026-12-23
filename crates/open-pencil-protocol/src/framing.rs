//! Bounded newline-delimited framing shared by stdio transports.

use std::io::{BufRead, Write};

use serde::Serialize;
use thiserror::Error;

/// Maximum default size of one framed message in bytes.
pub const DEFAULT_MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

/// Failures while reading or writing one newline-delimited message.
#[derive(Debug, Error)]
pub enum FramingError {
    /// Underlying stream failed.
    #[error("i/o error: {0}")]
    Io(String),
    /// The line exceeded the configured byte limit and was discarded.
    #[error("message exceeds the {limit}-byte limit")]
    TooLarge {
        /// Configured limit in bytes.
        limit: usize,
    },
    /// The line was not valid UTF-8.
    #[error("message is not valid UTF-8")]
    InvalidUtf8,
    /// Serializing the outgoing message failed.
    #[error("serialization failed: {0}")]
    Serialize(String),
}

/// Reads one newline-delimited UTF-8 line with a hard byte limit.
///
/// When a line is longer than `max_bytes`, the rest of the line is consumed and discarded before
/// returning [`FramingError::TooLarge`], so the caller can keep reading the stream. A final line
/// without a trailing newline is accepted at EOF. Empty lines are returned as empty strings.
pub fn read_ndjson_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, FramingError> {
    let mut buffer = Vec::with_capacity(max_bytes.min(256));
    let mut too_large = false;
    loop {
        let available = reader
            .fill_buf()
            .map_err(|error| FramingError::Io(error.to_string()))?;
        if available.is_empty() {
            if too_large {
                return Err(FramingError::TooLarge { limit: max_bytes });
            }
            if buffer.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(newline) = available.iter().position(|byte| *byte == b'\n') {
            if !too_large {
                if buffer.len() + newline > max_bytes {
                    too_large = true;
                    buffer.clear();
                } else {
                    buffer.extend_from_slice(&available[..newline]);
                }
            }
            reader.consume(newline + 1);
            if too_large {
                return Err(FramingError::TooLarge { limit: max_bytes });
            }
            if buffer.last() == Some(&b'\r') {
                buffer.pop();
            }
            break;
        }
        let available_len = available.len();
        if !too_large {
            if buffer.len() + available_len > max_bytes {
                too_large = true;
                buffer.clear();
            } else {
                buffer.extend_from_slice(available);
            }
        }
        reader.consume(available_len);
    }
    String::from_utf8(buffer)
        .map(Some)
        .map_err(|_| FramingError::InvalidUtf8)
}

/// Encodes a value as one compact NDJSON line including the trailing newline.
pub fn encode_ndjson_line<T: Serialize>(value: &T) -> Result<String, FramingError> {
    let mut line =
        serde_json::to_string(value).map_err(|error| FramingError::Serialize(error.to_string()))?;
    line.push('\n');
    Ok(line)
}

/// Writes a value as one compact NDJSON line and flushes the writer.
///
/// Returns the number of bytes written including the newline.
pub fn write_ndjson_line<W: Write, T: Serialize>(
    writer: &mut W,
    value: &T,
) -> Result<usize, FramingError> {
    let mut line = Vec::with_capacity(128);
    serde_json::to_writer(&mut line, value)
        .map_err(|error| FramingError::Serialize(error.to_string()))?;
    line.push(b'\n');
    writer
        .write_all(&line)
        .map_err(|error| FramingError::Io(error.to_string()))?;
    writer
        .flush()
        .map_err(|error| FramingError::Io(error.to_string()))?;
    Ok(line.len())
}

/// Writes one pre-encoded JSON text as an NDJSON line and flushes the writer.
///
/// The caller is responsible for the text already being compact JSON without newlines.
pub fn write_ndjson_text<W: Write>(writer: &mut W, text: &str) -> Result<usize, FramingError> {
    writer
        .write_all(text.as_bytes())
        .map_err(|error| FramingError::Io(error.to_string()))?;
    writer
        .write_all(b"\n")
        .map_err(|error| FramingError::Io(error.to_string()))?;
    writer
        .flush()
        .map_err(|error| FramingError::Io(error.to_string()))?;
    Ok(text.len().saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_bounded_lines_and_final_line_without_newline() {
        let mut reader = Cursor::new(b"one\n\ntwo\r\nthree".to_vec());
        let mut lines = Vec::new();
        while let Some(line) = read_ndjson_line(&mut reader, 16).unwrap() {
            lines.push(line);
        }
        assert_eq!(lines, vec!["one", "", "two", "three"]);
    }

    #[test]
    fn oversized_line_is_drained_and_reported() {
        let mut reader = Cursor::new(b"123456789\nok\n".to_vec());
        assert!(matches!(
            read_ndjson_line(&mut reader, 4),
            Err(FramingError::TooLarge { limit: 4 })
        ));
        assert_eq!(
            read_ndjson_line(&mut reader, 4).unwrap().as_deref(),
            Some("ok")
        );
        assert_eq!(read_ndjson_line(&mut reader, 4).unwrap(), None);
    }

    #[test]
    fn invalid_utf8_is_rejected() {
        let mut reader = Cursor::new(vec![0xff, b'\n']);
        assert!(matches!(
            read_ndjson_line(&mut reader, 16),
            Err(FramingError::InvalidUtf8)
        ));
    }

    #[test]
    fn writes_compact_line() {
        let mut output = Vec::new();
        let written = write_ndjson_line(&mut output, &serde_json::json!({"a": 1})).unwrap();
        assert_eq!(output, b"{\"a\":1}\n");
        assert_eq!(written, output.len());
    }
}
