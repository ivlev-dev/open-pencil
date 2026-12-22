//! Errors returned by editor commands.

use open_pencil_graph::DocumentError;
use thiserror::Error;

/// Errors returned by the editor layer.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum EditorError {
    /// A document operation failed.
    #[error(transparent)]
    Document(#[from] DocumentError),
    /// The editor has no current page.
    #[error("editor has no current page")]
    NoCurrentPage,
    /// An operation requires a non-empty selection.
    #[error("operation requires a non-empty selection")]
    EmptySelection,
    /// A value failed validation.
    #[error("invalid value for {field}: {reason}")]
    InvalidValue {
        /// The property or parameter name.
        field: &'static str,
        /// Why the value was rejected.
        reason: String,
    },
    /// An operation is not valid in the current state.
    #[error("invalid operation: {0}")]
    InvalidOperation(String),
    /// A snapshot carried an invalid editor state.
    #[error("invalid editor snapshot: {0}")]
    InvalidSnapshot(String),
    /// Serialization or deserialization failed.
    #[error("{format} serialization failed: {message}")]
    Serialization {
        /// Format name.
        format: &'static str,
        /// Underlying error message.
        message: String,
    },
}
