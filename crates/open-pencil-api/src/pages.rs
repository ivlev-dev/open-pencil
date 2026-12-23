//! Page management on the public API facade.

use open_pencil_graph::NodeId;
use serde::{Deserialize, Serialize};

use crate::{ApiError, OpenPencilApi};

/// Summary of a page root in document order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInfo {
    /// Page root identifier.
    pub id: NodeId,
    /// Display name.
    pub name: String,
    /// Whether this page is currently active in the editor.
    pub is_current: bool,
}

impl OpenPencilApi {
    /// Returns the ordered page root identifiers.
    #[must_use]
    pub fn page_ids(&self) -> &[NodeId] {
        self.editor.page_ids()
    }

    /// Lists page roots with their names and current-page flag.
    #[must_use]
    pub fn list_pages(&self) -> Vec<PageInfo> {
        let current = self.editor.state().current_page;
        self.editor
            .page_ids()
            .iter()
            .copied()
            .map(|id| PageInfo {
                id,
                name: self
                    .document()
                    .get(id)
                    .map_or_else(String::new, |node| node.name.to_string()),
                is_current: current == Some(id),
            })
            .collect()
    }

    /// Returns the current page root.
    pub fn current_page(&self) -> Result<NodeId, ApiError> {
        Ok(self.editor.current_page()?)
    }

    /// Creates a page, switches to it, and records an undo step.
    pub fn create_page(&mut self, name: impl Into<String>) -> Result<NodeId, ApiError> {
        Ok(self.editor.create_page(name.into())?)
    }

    /// Switches the current page and clears the selection.
    pub fn switch_page(&mut self, page: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.switch_page(page)?)
    }

    /// Renames a page root.
    pub fn rename_page(&mut self, page: NodeId, name: impl Into<String>) -> Result<(), ApiError> {
        Ok(self.editor.rename_page(page, name.into())?)
    }

    /// Moves a page root to a final index in the page list.
    pub fn move_page(&mut self, page: NodeId, index: usize) -> Result<(), ApiError> {
        Ok(self.editor.move_page(page, index)?)
    }

    /// Duplicates a page subtree at an optional page index.
    pub fn duplicate_page(
        &mut self,
        page: NodeId,
        index: Option<usize>,
    ) -> Result<NodeId, ApiError> {
        Ok(self.editor.duplicate_page(page, index)?)
    }

    /// Deletes a page root and its subtree, returning the deleted node count.
    pub fn delete_page(&mut self, page: NodeId) -> Result<usize, ApiError> {
        Ok(self.editor.delete_page(page)?)
    }
}
