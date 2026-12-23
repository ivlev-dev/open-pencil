//! CLI error type and exit codes.

use thiserror::Error;

/// Error returned by a CLI command.
#[derive(Debug, Error)]
pub enum CliError {
    /// Invalid command usage or unsupported operation.
    #[error("{0}")]
    Usage(String),
    /// Invalid command input file or document data.
    #[error("{0}")]
    Input(String),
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
    /// JSON-RPC-style tool failure.
    #[error("{}", rpc_error_message(*.0, .1))]
    Rpc(i64, String),
    /// MCP server failed.
    #[error(transparent)]
    Mcp(#[from] open_pencil_mcp::McpError),
    /// Local library store failed.
    #[error(transparent)]
    Store(#[from] open_pencil_store::StoreError),
    /// JSON serialization failed.
    #[error("serialization failed: {0}")]
    Serialization(String),
}

fn rpc_error_message(code: i64, message: &str) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "error": {"code": code, "message": message},
    })
    .to_string()
}

impl CliError {
    /// Creates a JSON-RPC-style error.
    pub fn rpc(code: i64, message: impl Into<String>) -> Self {
        Self::Rpc(code, message.into())
    }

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
            Self::Usage(_) | Self::Input(_) => 2,
            Self::Rpc(code, _) => {
                if matches!(
                    *code,
                    open_pencil_protocol::PARSE_ERROR
                        | open_pencil_protocol::INVALID_REQUEST
                        | open_pencil_protocol::INVALID_PARAMS
                        | open_pencil_protocol::UNAUTHORIZED
                ) {
                    2
                } else {
                    1
                }
            }
            Self::Message(_)
            | Self::Io { .. }
            | Self::IoFormat(_)
            | Self::Tool(_)
            | Self::Mcp(_)
            | Self::Store(_)
            | Self::Serialization(_) => 1,
        }
    }
}
