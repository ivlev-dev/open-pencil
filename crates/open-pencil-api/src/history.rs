//! Undo and redo history controls.

use crate::{ApiError, OpenPencilApi};

impl OpenPencilApi {
    /// Whether there is an undo step.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.editor.can_undo()
    }

    /// Whether there is a redo step.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.editor.can_redo()
    }

    /// Undoes the latest history step.
    pub fn undo(&mut self) -> Result<bool, ApiError> {
        Ok(self.editor.undo()?)
    }

    /// Redoes the next history step.
    pub fn redo(&mut self) -> Result<bool, ApiError> {
        Ok(self.editor.redo()?)
    }

    /// Returns the label of the next undo step.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        self.editor.undo_label()
    }

    /// Returns the label of the next redo step.
    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.editor.redo_label()
    }

    /// Clears undo and redo history.
    pub fn clear_history(&mut self) {
        self.editor.clear_history();
    }

    /// Changes the undo history step limit.
    pub fn set_history_limit(&mut self, limit: usize) {
        self.editor.set_history_limit(limit);
    }
}
