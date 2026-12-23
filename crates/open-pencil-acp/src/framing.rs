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
    consumed: usize,
    max_bytes: usize,
    failed: bool,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    pub(crate) fn new(reader: R, max_bytes: usize) -> Self {
        Self {
            reader,
            buffer: Vec::with_capacity(max_bytes.min(8192)),
            consumed: 0,
            max_bytes,
            failed: false,
        }
    }

    fn compact(&mut self) {
        if self.consumed > 0 {
            let remaining = self.buffer.len().saturating_sub(self.consumed);
            self.buffer.copy_within(self.consumed.., 0);
            self.buffer.truncate(remaining);
            self.consumed = 0;
        }
    }

    fn fail(&mut self, error: LineError) -> Result<Option<&str>, LineError> {
        self.failed = true;
        self.buffer.clear();
        self.consumed = 0;
        Err(error)
    }

    pub(crate) async fn next_line(&mut self) -> Result<Option<&str>, LineError> {
        if self.failed {
            return Err(LineError::Io("reader is closed".to_owned()));
        }
        self.compact();
        loop {
            if let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
                if position > self.max_bytes {
                    return self.fail(LineError::TooLarge);
                }
                let end = if position > 0 && self.buffer[position - 1] == b'\r' {
                    position - 1
                } else {
                    position
                };
                self.consumed = position + 1;
                if std::str::from_utf8(&self.buffer[..end]).is_err() {
                    return self.fail(LineError::InvalidUtf8);
                }
                return Ok(Some(match std::str::from_utf8(&self.buffer[..end]) {
                    Ok(line) => line,
                    Err(_) => return Err(LineError::InvalidUtf8),
                }));
            }
            if self.buffer.len() > self.max_bytes {
                return self.fail(LineError::TooLarge);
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
                return self.fail(LineError::IncompleteLine);
            }
            self.buffer.extend_from_slice(&chunk[..read]);
            if let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
                if position > self.max_bytes {
                    return self.fail(LineError::TooLarge);
                }
            } else if self.buffer.len() > self.max_bytes {
                return self.fail(LineError::TooLarge);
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
        assert_eq!(lines.next_line().await.unwrap(), Some("12345678"));
        assert_eq!(lines.next_line().await.unwrap(), Some("ok"));
        assert!(matches!(lines.next_line().await, Ok(None)));

        let (mut writer, reader) = duplex(32);
        let mut lines = LineReader::new(reader, 8);
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            writer.write_all(b"123456789\n").await.unwrap();
        });
        assert!(matches!(lines.next_line().await, Err(LineError::TooLarge)));
    }

    #[tokio::test]
    async fn compacts_consumed_prefix_and_keeps_limits() {
        let (mut writer, reader) = duplex(64);
        let mut lines = LineReader::new(reader, 8);
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            writer
                .write_all(b"12345678\nok\r\n\n123456789\n")
                .await
                .unwrap();
        });
        assert_eq!(lines.next_line().await.unwrap(), Some("12345678"));
        assert_eq!(lines.next_line().await.unwrap(), Some("ok"));
        assert_eq!(lines.next_line().await.unwrap(), Some(""));
        assert!(matches!(lines.next_line().await, Err(LineError::TooLarge)));
        assert!(matches!(lines.next_line().await, Err(LineError::Io(_))));
    }
}
