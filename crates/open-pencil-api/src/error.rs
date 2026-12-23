//! Unified error type for the public API facade.

use open_pencil_editor::EditorError;
use open_pencil_graph::DocumentError;
use open_pencil_io::IoError;
use open_pencil_tools::ToolError;
use thiserror::Error;

/// Every failure the public API can return.
#[derive(Debug, Error)]
pub enum ApiError {
    /// A document graph operation failed.
    #[error(transparent)]
    Document(#[from] DocumentError),
    /// An editor command failed.
    #[error(transparent)]
    Editor(#[from] EditorError),
    /// Reading or writing a document failed.
    #[error(transparent)]
    Io(#[from] IoError),
    /// A tool-layer operation failed.
    #[error(transparent)]
    Tool(#[from] ToolError),
    /// JSON serialization or deserialization failed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
