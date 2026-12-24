//! Editor snapshot capture and restoration.

use std::collections::HashSet;

use open_pencil_graph::Document;
use serde::Serialize;

use crate::{Editor, EditorError, EditorSnapshot, EditorState};

#[derive(Serialize)]
struct EditorSnapshotRef<'a> {
    document: &'a Document,
    state: &'a EditorState,
}

impl Editor {
    // ----- snapshots -------------------------------------------------------

    /// Captures a serializable snapshot of the document and editor state.
    #[must_use]
    pub fn snapshot(&self) -> EditorSnapshot {
        EditorSnapshot {
            document: self.document().snapshot(),
            state: self.state().clone(),
        }
    }

    /// Restores an editor from a snapshot. History is not persisted in snapshots.
    pub fn from_snapshot(snapshot: EditorSnapshot) -> Result<Self, EditorError> {
        let document = Document::from_snapshot(snapshot.document)?;
        let mut state = snapshot.state;
        match state.current_page {
            Some(page) if document.is_page(page) => {}
            Some(page) => {
                return Err(EditorError::InvalidSnapshot(format!(
                    "current page {page} is not a page root"
                )));
            }
            None => {
                state.current_page = document.default_page();
            }
        }
        let mut seen = HashSet::with_capacity(state.selection.len());
        for id in &state.selection {
            if !document.contains(*id) || document.is_page(*id) {
                return Err(EditorError::InvalidSnapshot(format!(
                    "selection contains invalid node {id}"
                )));
            }
            if !seen.insert(*id) {
                return Err(EditorError::InvalidSnapshot(format!(
                    "selection contains duplicate node {id}"
                )));
            }
        }
        state.document_version = document.revision();
        Ok(Self::from_parts(document, state))
    }

    /// Builds an editor from a live document and state without serializing the document.
    pub fn from_document_with_state(
        document: Document,
        mut state: EditorState,
    ) -> Result<Self, EditorError> {
        document.validate()?;
        match state.current_page {
            Some(page) if document.is_page(page) => {}
            Some(page) => {
                return Err(EditorError::InvalidSnapshot(format!(
                    "current page {page} is not a page root"
                )));
            }
            None => {
                state.current_page = document.default_page();
            }
        }
        let mut seen = HashSet::with_capacity(state.selection.len());
        for id in &state.selection {
            if !document.contains(*id) || document.is_page(*id) {
                return Err(EditorError::InvalidSnapshot(format!(
                    "selection contains invalid node {id}"
                )));
            }
            if !seen.insert(*id) {
                return Err(EditorError::InvalidSnapshot(format!(
                    "selection contains duplicate node {id}"
                )));
            }
        }
        state.document_version = document.revision();
        Ok(Self::from_parts(document, state))
    }

    /// Serializes an editor snapshot to JSON.
    pub fn to_json(&self) -> Result<String, EditorError> {
        let snapshot = EditorSnapshotRef {
            document: self.document(),
            state: self.state(),
        };
        serde_json::to_string(&snapshot).map_err(|error| EditorError::Serialization {
            format: "json",
            message: error.to_string(),
        })
    }

    /// Restores an editor from JSON.
    pub fn from_json(text: &str) -> Result<Self, EditorError> {
        let snapshot: EditorSnapshot =
            serde_json::from_str(text).map_err(|error| EditorError::Serialization {
                format: "json",
                message: error.to_string(),
            })?;
        Self::from_snapshot(snapshot)
    }

    /// Serializes an editor snapshot to postcard bytes.
    pub fn to_postcard(&self) -> Result<Vec<u8>, EditorError> {
        let snapshot = EditorSnapshotRef {
            document: self.document(),
            state: self.state(),
        };
        postcard::to_allocvec(&snapshot).map_err(|error| EditorError::Serialization {
            format: "postcard",
            message: error.to_string(),
        })
    }

    /// Restores an editor from postcard bytes.
    pub fn from_postcard(bytes: &[u8]) -> Result<Self, EditorError> {
        let snapshot: EditorSnapshot =
            postcard::from_bytes(bytes).map_err(|error| EditorError::Serialization {
                format: "postcard",
                message: error.to_string(),
            })?;
        Self::from_snapshot(snapshot)
    }
}
