//! Errors returned by the `MCP` server.

use open_pencil_protocol::FramingError;
use open_pencil_tools::ToolError;
use thiserror::Error;

/// Failures of configuration, transport, or protocol handling.
#[derive(Debug, Error)]
pub enum McpError {
    /// Server configuration was invalid.
    #[error("invalid MCP configuration: {0}")]
    Config(String),
    /// A stream operation failed.
    #[error("i/o error: {0}")]
    Io(String),
    /// JSON-RPC framing failed.
    #[error("framing error: {0}")]
    Framing(String),
    /// JSON serialization failed.
    #[error("serialization failed: {0}")]
    Serialization(String),
    /// The `HTTP` transport failed.
    #[error("HTTP transport error: {0}")]
    Http(String),
    /// A tool or context operation failed.
    #[error(transparent)]
    Tool(#[from] ToolError),
}

impl From<FramingError> for McpError {
    fn from(error: FramingError) -> Self {
        match error {
            FramingError::Io(message) => Self::Io(message),
            other => Self::Framing(other.to_string()),
        }
    }
}
