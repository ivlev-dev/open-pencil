//! CLI error type and exit codes.

use thiserror::Error;

/// Error returned by a CLI command.
#[derive(Debug, Error)]
pub enum CliError {
    /// Invalid command usage or unsupported operation.
    #[error("{0}")]
    Usage(String),
    /// A runtime failure with a user-facing message.
    #[error("{0}")]
    Message(String),
    /// Filesystem operation failed.
    #[error("{operation} failed: {message}")]
    Io {
        /// Operation name.
        operation: &'static str,
        /// Error message.
        message: String,
    },
    /// Document IO failed.
    #[error(transparent)]
    IoFormat(#[from] open_pencil_io::IoError),
    /// Tool execution failed.
    #[error(transparent)]
    Tool(#[from] open_pencil_tools::ToolError),
    /// MCP server failed.
    #[error(transparent)]
    Mcp(#[from] open_pencil_mcp::McpError),
    /// JSON serialization failed.
    #[error("serialization failed: {0}")]
    Serialization(String),
}

impl CliError {
    /// Creates an I/O error from a `std::io::Error`.
    pub fn io(operation: &'static str, error: &std::io::Error) -> Self {
        Self::Io {
            operation,
            message: error.to_string(),
        }
    }

    /// Process exit code for this error.
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_) => 2,
            Self::Message(_)
            | Self::Io { .. }
            | Self::IoFormat(_)
            | Self::Tool(_)
            | Self::Mcp(_)
            | Self::Serialization(_) => 1,
        }
    }
}
