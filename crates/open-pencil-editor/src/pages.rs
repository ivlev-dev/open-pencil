//! Page navigation and page-management commands.

use open_pencil_graph::{DocumentError, NodeId};
use smol_str::SmolStr;

use crate::{Editor, EditorError};

impl Editor {
    /// Returns the ordered page roots of the document.
    #[must_use]
    pub fn page_ids(&self) -> &[NodeId] {
        self.document.pages()
    }

    /// Switches the current page, clearing selection and emitting page events.
    ///
    /// Page switching is navigation state, not a document edit: it does not mark the document
    /// dirty or add an undo step. Undo and redo restore the page captured with each edit.
    pub fn switch_page(&mut self, page: NodeId) -> Result<(), EditorError> {
        if !self.document.is_page(page) {
            return Err(EditorError::InvalidOperation(format!(
                "node {page} is not a page root"
            )));
        }
        if self.state.current_page == Some(page) {
            return Ok(());
        }
        let before = self.context();
        self.state.current_page = Some(page);
        self.state.selection.clear();
        self.notify(&before, false);
        Ok(())
    }

    /// Alias for [`Editor::switch_page`].
    pub fn set_current_page(&mut self, page: NodeId) -> Result<(), EditorError> {
        self.switch_page(page)
    }

    /// Adds a page root, switches to it, and records an undoable history step.
    pub fn create_page(&mut self, name: impl Into<SmolStr>) -> Result<NodeId, EditorError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(EditorError::InvalidValue {
                field: "name",
                reason: "page name must not be empty".to_owned(),
            });
        }
        let before = self.context();
        let mut tx = self.document.transaction();
        let id = tx.create_page(name)?;
        let changes = tx.commit()?;
        self.state.selection.clear();
        self.state.current_page = Some(id);
        self.finish_edit(&before, changes, "Create page", None);
        Ok(id)
    }

    /// Deletes a page root and its subtree, switching to a remaining page when needed.
    pub fn delete_page(&mut self, page: NodeId) -> Result<usize, EditorError> {
        if !self.document.is_page(page) {
            return Err(EditorError::InvalidOperation(format!(
                "node {page} is not a page root"
            )));
        }
        let before = self.context();
        let mut tx = self.document.transaction();
        let deleted = tx.delete_page(page)?;
        let changes = tx.commit()?;
        if self
            .state
            .current_page
            .is_none_or(|current| !self.document.is_page(current))
        {
            self.state.current_page = self.document.default_page();
        }
        let selection = std::mem::take(&mut self.state.selection);
        self.state.selection = self.sanitize_selection(selection);
        self.finish_edit(&before, changes, "Delete page", None);
        Ok(deleted)
    }

    /// Renames a page root.
    pub fn rename_page(
        &mut self,
        page: NodeId,
        name: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        if !self.document.is_page(page) {
            return Err(EditorError::InvalidOperation(format!(
                "node {page} is not a page root"
            )));
        }
        let name = name.into();
        if name.trim().is_empty() {
            return Err(EditorError::InvalidValue {
                field: "name",
                reason: "page name must not be empty".to_owned(),
            });
        }
        self.with_tx("Rename page", None, |tx| {
            tx.rename(page, name)?;
            Ok(((), None))
        })
    }

    /// Moves a node under a new parent at the given final child index.
    pub fn reparent_node(
        &mut self,
        id: NodeId,
        new_parent: NodeId,
        index: usize,
    ) -> Result<(), EditorError> {
        self.with_tx("Reparent", None, |tx| {
            tx.reparent(id, new_parent, index)?;
            Ok(((), None))
        })
    }

    /// Moves a node onto a page root, preserving its absolute position.
    pub fn move_node_to_page(&mut self, id: NodeId, page: NodeId) -> Result<(), EditorError> {
        if !self.document.is_page(page) {
            return Err(EditorError::InvalidOperation(format!(
                "node {page} is not a page root"
            )));
        }
        let absolute = self
            .document
            .absolute_transform(id)
            .ok_or(DocumentError::NodeNotFound(id))?;
        let index = self.document.children(page).map_or(0, <[NodeId]>::len);
        self.with_tx("Move to page", None, |tx| {
            tx.reparent(id, page, index)?;
            tx.move_to(id, absolute.x, absolute.y)?;
            Ok(((), Some(vec![id])))
        })
    }
}
