//! Errors surfaced by the application controller and formatted for the UI.

use open_pencil_editor::EditorError;
use open_pencil_graph::DocumentError;
use open_pencil_io::IoError;
use open_pencil_store::StoreError;

/// Failure while loading or mutating the local library.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// The catalog or document files rejected the operation.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The background store worker is not reachable.
    #[error("{0}")]
    Unavailable(String),
    /// Document codec failure while reading or writing a `.fig` family file.
    #[error(transparent)]
    Io(#[from] IoError),
    /// The editor rejected a command or could not wrap the document.
    #[error(transparent)]
    Editor(#[from] EditorError),
    /// The document graph rejected an operation.
    #[error(transparent)]
    Document(#[from] DocumentError),
    /// Invalid input or a rejected controller request.
    #[error("{0}")]
    Message(String),
}

impl AppError {
    /// A concise message that is safe to show in a snackbar or error panel.
    pub fn user_message(&self) -> String {
        match self {
            Self::Store(error) => match error {
                StoreError::InvalidInput { kind, reason } => match (*kind, *reason) {
                    ("name", "must not be empty") => "Name is required.".to_owned(),
                    ("name", _) => {
                        "Use a name of at most 255 characters without control characters."
                            .to_owned()
                    }
                    _ => format!("Invalid {kind}: {reason}"),
                },
                StoreError::ProjectNotFound(_) => "That project no longer exists.".to_owned(),
                StoreError::DesignNotFound(_) => "That design no longer exists.".to_owned(),
                StoreError::DocumentNotFound(_) => "The design file is missing.".to_owned(),
                StoreError::DocumentLocked { .. } => {
                    "The design is locked by another writer.".to_owned()
                }
                StoreError::ExternalModification { .. } => {
                    "The design changed outside OpenPencil.".to_owned()
                }
                StoreError::DataDirUnavailable(_) => {
                    "Could not locate the application data folder.".to_owned()
                }
                StoreError::SymlinkNotAllowed { .. } | StoreError::InvalidPath { .. } => {
                    "The library contains an invalid path.".to_owned()
                }
                StoreError::FileNotFound { .. } => "A library file is missing.".to_owned(),
                other => format!("Storage error: {other}"),
            },
            Self::Io(error) => format!("Could not read or write the design: {error}"),
            Self::Editor(error) => format!("Editor error: {error}"),
            Self::Document(error) => format!("Document error: {error}"),
            Self::Unavailable(_) | Self::Message(_) => self.to_string(),
        }
    }
}
