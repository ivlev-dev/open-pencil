//! Structured errors returned by tool execution.

use open_pencil_editor::EditorError;
use open_pencil_graph::DocumentError;
use open_pencil_io::IoError;
use open_pencil_layout::LayoutError;
use open_pencil_render::RenderError;
use open_pencil_text::TextError;
use thiserror::Error;

/// JSON-RPC code used for invalid tool arguments and unknown tools.
pub const TOOL_INVALID_PARAMS: i64 = -32602;
/// JSON-RPC code used when policy denies access to a tool or path.
pub const TOOL_ACCESS_DENIED: i64 = -32001;
/// JSON-RPC code used when a resource or output limit is exceeded.
pub const TOOL_LIMIT_EXCEEDED: i64 = -32003;
/// JSON-RPC code used for tool execution failures.
pub const TOOL_EXECUTION_ERROR: i64 = -32000;

/// Every failure a tool can report.
#[derive(Debug, Error)]
pub enum ToolError {
    /// The requested tool name is not registered.
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    /// Arguments did not match the tool's input schema.
    #[error("invalid arguments for {tool}: {message}")]
    InvalidArguments {
        /// Tool name.
        tool: String,
        /// Validation failure description.
        message: String,
    },
    /// A domain value failed validation.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// A node identifier does not name a live node.
    #[error("node not found: {0}")]
    NodeNotFound(String),
    /// A page reference does not name a page.
    #[error("page not found: {0}")]
    PageNotFound(String),
    /// The path policy denied a path.
    #[error("access denied: {0}")]
    AccessDenied(String),
    /// A configured limit was exceeded.
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    /// A document operation failed.
    #[error(transparent)]
    Document(#[from] DocumentError),
    /// An editor operation failed.
    #[error(transparent)]
    Editor(#[from] EditorError),
    /// Document format IO failed.
    #[error(transparent)]
    IoFormat(#[from] IoError),
    /// Rendering or PNG encoding failed.
    #[error(transparent)]
    Render(#[from] RenderError),
    /// Layout computation failed.
    #[error(transparent)]
    Layout(#[from] LayoutError),
    /// Text measurement failed.
    #[error(transparent)]
    Text(#[from] TextError),
    /// Filesystem access failed.
    #[error("{operation} failed: {message}")]
    Io {
        /// Operation that failed.
        operation: &'static str,
        /// Underlying error message.
        message: String,
    },
    /// JSON serialization or deserialization failed.
    #[error("serialization failed: {0}")]
    Serialization(String),
}

impl ToolError {
    /// JSON-RPC-friendly numeric error code.
    #[must_use]
    pub const fn code(&self) -> i64 {
        match self {
            Self::UnknownTool(_) | Self::InvalidArguments { .. } | Self::InvalidInput(_) => {
                TOOL_INVALID_PARAMS
            }
            Self::AccessDenied(_) => TOOL_ACCESS_DENIED,
            Self::LimitExceeded(_) => TOOL_LIMIT_EXCEEDED,
            Self::NodeNotFound(_)
            | Self::PageNotFound(_)
            | Self::Document(_)
            | Self::Editor(_)
            | Self::IoFormat(_)
            | Self::Render(_)
            | Self::Layout(_)
            | Self::Text(_)
            | Self::Io { .. }
            | Self::Serialization(_) => TOOL_EXECUTION_ERROR,
        }
    }

    /// Creates an I/O error from a `std::io::Error`.
    pub fn io_from(operation: &'static str, error: &std::io::Error) -> Self {
        Self::Io {
            operation,
            message: error.to_string(),
        }
    }
}
