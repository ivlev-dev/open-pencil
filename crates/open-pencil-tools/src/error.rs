//! Structured errors returned by tool execution.

use open_pencil_editor::EditorError;
use open_pencil_graph::DocumentError;
use open_pencil_io::IoError;
use open_pencil_layout::LayoutError;
use open_pencil_protocol::{JsonRpcError, tool_error_to_jsonrpc};
use open_pencil_render::RenderError;
use open_pencil_text::TextError;
use serde_json::{Value, json};
use thiserror::Error;

/// JSON-RPC code used for invalid tool arguments and unknown tools.
pub const TOOL_INVALID_PARAMS: i64 = -32602;
/// JSON-RPC code used when policy denies access to a tool or path.
pub const TOOL_ACCESS_DENIED: i64 = -32001;
/// JSON-RPC code used when a resource or output limit is exceeded.
pub const TOOL_LIMIT_EXCEEDED: i64 = -32003;
/// JSON-RPC code used for tool execution failures.
pub const TOOL_EXECUTION_ERROR: i64 = -32000;
/// JSON-RPC code used when a tool execution exceeds its time budget.
pub const TOOL_TIMEOUT: i64 = -32004;
/// JSON-RPC code used when a tool execution exceeds its operation budget.
pub const TOOL_BUDGET_EXCEEDED: i64 = -32005;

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
    /// A tool execution exceeded its wall-clock budget.
    #[error("tool execution timed out: {0}")]
    Timeout(String),
    /// A tool execution exceeded its operation budget.
    #[error("tool execution budget exceeded: {0}")]
    BudgetExceeded(String),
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
            Self::Timeout(_) => TOOL_TIMEOUT,
            Self::BudgetExceeded(_) => TOOL_BUDGET_EXCEEDED,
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

    /// Stable machine-readable error kind.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::UnknownTool(_) => "unknown_tool",
            Self::InvalidArguments { .. } => "invalid_arguments",
            Self::InvalidInput(_) => "invalid_input",
            Self::NodeNotFound(_) => "node_not_found",
            Self::PageNotFound(_) => "page_not_found",
            Self::AccessDenied(_) => "access_denied",
            Self::LimitExceeded(_) => "limit_exceeded",
            Self::Timeout(_) => "timeout",
            Self::BudgetExceeded(_) => "budget_exceeded",
            Self::Document(_) => "document",
            Self::Editor(_) => "editor",
            Self::IoFormat(_) => "io_format",
            Self::Render(_) => "render",
            Self::Layout(_) => "layout",
            Self::Text(_) => "text",
            Self::Io { .. } => "io",
            Self::Serialization(_) => "serialization",
        }
    }

    /// Structured details for JSON-RPC error payloads.
    #[must_use]
    pub fn details(&self) -> Value {
        match self {
            Self::UnknownTool(name) => json!({"name": name}),
            Self::InvalidArguments { tool, message } => {
                json!({"tool": tool, "message": message})
            }
            Self::InvalidInput(message)
            | Self::NodeNotFound(message)
            | Self::PageNotFound(message)
            | Self::AccessDenied(message)
            | Self::LimitExceeded(message)
            | Self::Timeout(message)
            | Self::BudgetExceeded(message)
            | Self::Serialization(message) => json!({"message": message}),
            Self::Document(error) => json!({"message": error.to_string()}),
            Self::Editor(error) => json!({"message": error.to_string()}),
            Self::IoFormat(error) => json!({"message": error.to_string()}),
            Self::Render(error) => json!({"message": error.to_string()}),
            Self::Layout(error) => json!({"message": error.to_string()}),
            Self::Text(error) => json!({"message": error.to_string()}),
            Self::Io { operation, message } => json!({"operation": operation, "message": message}),
        }
    }

    /// Whether this error is a budget or timeout failure.
    #[must_use]
    pub const fn is_budget_error(&self) -> bool {
        matches!(self, Self::Timeout(_) | Self::BudgetExceeded(_))
    }

    /// Converts the failure into a structured JSON-RPC error for a tool call.
    #[must_use]
    pub fn to_jsonrpc(&self, tool: &str) -> JsonRpcError {
        tool_error_to_jsonrpc(
            tool,
            self.kind(),
            self.code(),
            self.to_string(),
            Some(self.details()),
        )
    }

    /// Creates an I/O error from a `std::io::Error`.
    pub fn io_from(operation: &'static str, error: &std::io::Error) -> Self {
        Self::Io {
            operation,
            message: error.to_string(),
        }
    }
}
