//! Bounded newline-delimited line framing.

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::error::AcpError;

/// Why reading a line ended.
#[derive(Debug)]
pub(crate) enum LineError {
    /// I/O failure.
    Io(String),
    /// The line exceeded the configured maximum.
    TooLarge,
    /// The line was not valid UTF-8.
    InvalidUtf8,
    /// The stream ended in the middle of a line.
    IncompleteLine,
}

impl From<LineError> for AcpError {
    fn from(error: LineError) -> Self {
        match error {
            LineError::Io(message) => Self::Transport(message),
            LineError::TooLarge => Self::Protocol("oversized line".to_owned()),
            LineError::InvalidUtf8 | LineError::IncompleteLine => {
                Self::Protocol("invalid line framing".to_owned())
            }
        }
    }
}

/// Reads newline-delimited UTF-8 lines while keeping memory bounded by `max_bytes`.
pub(crate) struct LineReader<R> {
    reader: R,
    buffer: Vec<u8>,
    max_bytes: usize,
    failed: bool,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    pub(crate) fn new(reader: R, max_bytes: usize) -> Self {
        Self {
            reader,
            buffer: Vec::new(),
            max_bytes,
            failed: false,
        }
    }

    pub(crate) async fn next_line(&mut self) -> Result<Option<String>, LineError> {
        if self.failed {
            return Err(LineError::Io("reader is closed".to_owned()));
        }
        loop {
            if let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let mut line: Vec<u8> = self.buffer.drain(..=position).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.len() > self.max_bytes {
                    self.failed = true;
                    self.buffer.clear();
                    return Err(LineError::TooLarge);
                }
                let text = String::from_utf8(line).map_err(|_| {
                    self.failed = true;
                    LineError::InvalidUtf8
                })?;
                return Ok(Some(text));
            }
            if self.buffer.len() > self.max_bytes {
                self.failed = true;
                self.buffer.clear();
                return Err(LineError::TooLarge);
            }
            let mut chunk = [0u8; 8192];
            let read = self
                .reader
                .read(&mut chunk)
                .await
                .map_err(|error| LineError::Io(error.to_string()))?;
            if read == 0 {
                if self.buffer.is_empty() {
                    return Ok(None);
                }
                self.failed = true;
                self.buffer.clear();
                return Err(LineError::IncompleteLine);
            }
            self.buffer.extend_from_slice(&chunk[..read]);
            if let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
                if position > self.max_bytes {
                    self.failed = true;
                    self.buffer.clear();
                    return Err(LineError::TooLarge);
                }
            } else if self.buffer.len() > self.max_bytes {
                self.failed = true;
                self.buffer.clear();
                return Err(LineError::TooLarge);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn reads_lines_and_enforces_limit() {
        let (mut writer, reader) = duplex(64);
        let mut lines = LineReader::new(reader, 8);
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            writer.write_all(b"12345678\nok\r\n").await.unwrap();
        });
        assert_eq!(
            lines.next_line().await.unwrap().as_deref(),
            Some("12345678")
        );
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("ok"));
        assert!(matches!(lines.next_line().await, Ok(None)));

        let (mut writer, reader) = duplex(32);
        let mut lines = LineReader::new(reader, 8);
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            writer.write_all(b"123456789\n").await.unwrap();
        });
        assert!(matches!(lines.next_line().await, Err(LineError::TooLarge)));
    }
}
