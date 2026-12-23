//! The `OpenPencilApi` facade over an editor and its document.

use open_pencil_editor::{Editor, EditorSnapshot};
use open_pencil_graph::{Document, DocumentKind, DocumentSnapshot};

use crate::ApiError;

/// Public facade over an `open-pencil-editor` editor and its document graph.
pub struct OpenPencilApi {
    pub(crate) editor: Editor,
}

impl OpenPencilApi {
    /// Creates an empty document of `kind` wrapped in an editor.
    #[must_use]
    pub fn new(kind: DocumentKind) -> Self {
        Self {
            editor: Editor::new(kind),
        }
    }

    /// Wraps an existing document after validating it.
    pub fn from_document(document: Document) -> Result<Self, ApiError> {
        Ok(Self {
            editor: Editor::with_document(document)?,
        })
    }

    /// Reads a supported document format from bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ApiError> {
        let document = open_pencil_io::read_document(bytes)?;
        Self::from_document(document)
    }

    /// Writes the document to its native archive format.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ApiError> {
        Ok(open_pencil_io::write_document(self.editor.document())?)
    }

    /// Restores an editor from a serializable snapshot.
    pub fn from_snapshot(snapshot: EditorSnapshot) -> Result<Self, ApiError> {
        Ok(Self {
            editor: Editor::from_snapshot(snapshot)?,
        })
    }

    /// Captures a serializable snapshot of the document and editor state.
    #[must_use]
    pub fn snapshot(&self) -> EditorSnapshot {
        self.editor.snapshot()
    }

    /// Serializes the editor snapshot to compact JSON.
    pub fn snapshot_json(&self) -> Result<String, ApiError> {
        Ok(self.editor.to_json()?)
    }

    /// Serializes the editor snapshot to a JSON value.
    pub fn snapshot_value(&self) -> Result<serde_json::Value, ApiError> {
        Ok(serde_json::to_value(self.editor.snapshot())?)
    }

    /// Restores an editor from a JSON snapshot.
    pub fn from_snapshot_json(text: &str) -> Result<Self, ApiError> {
        Ok(Self {
            editor: Editor::from_json(text)?,
        })
    }

    /// Serializes the document snapshot to compact JSON.
    pub fn document_json(&self) -> Result<String, ApiError> {
        Ok(self.editor.document().to_json()?)
    }

    /// Restores a document from a document JSON snapshot.
    pub fn from_document_json(text: &str) -> Result<Self, ApiError> {
        let document = Document::from_json(text)?;
        Self::from_document(document)
    }

    /// Captures a serializable snapshot of the document alone.
    #[must_use]
    pub fn document_snapshot(&self) -> DocumentSnapshot {
        self.editor.document().snapshot()
    }

    /// Returns the underlying editor.
    #[must_use]
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Returns the underlying document.
    #[must_use]
    pub fn document(&self) -> &Document {
        self.editor.document()
    }

    /// Consumes the facade and returns the editor.
    #[must_use]
    pub fn into_editor(self) -> Editor {
        self.editor
    }

    /// Consumes the facade and returns the document.
    #[must_use]
    pub fn into_document(self) -> Document {
        self.editor.into_document()
    }
}

impl Default for OpenPencilApi {
    fn default() -> Self {
        Self::new(DocumentKind::Design)
    }
}

impl std::fmt::Debug for OpenPencilApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenPencilApi")
            .field("kind", &self.document().kind())
            .field("name", &self.document().name())
            .field("revision", &self.document().revision())
            .field("node_count", &self.document().node_count())
            .finish()
    }
}
