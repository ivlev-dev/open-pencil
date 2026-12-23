//! Node creation, lookup, updates, selection, and structural operations.

use open_pencil_editor::EditorError;
use open_pencil_graph::{DocumentError, Node, NodeId, NodeKind, Paint, Rect, Stroke};

use crate::{ApiError, OpenPencilApi, TextStyle};

/// Partial node update applied field by field.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeUpdate {
    /// New display name.
    pub name: Option<String>,
    /// New parent-relative X position.
    pub x: Option<f32>,
    /// New parent-relative Y position.
    pub y: Option<f32>,
    /// New width.
    pub width: Option<f32>,
    /// New height.
    pub height: Option<f32>,
    /// New opacity in `0.0..=1.0`.
    pub opacity: Option<f32>,
    /// Replacement fills.
    pub fills: Option<Vec<Paint>>,
    /// Replacement strokes.
    pub strokes: Option<Vec<Stroke>>,
    /// New rotation in degrees clockwise.
    pub rotation: Option<f32>,
    /// New uniform corner radius.
    pub corner_radius: Option<f32>,
    /// New visibility.
    pub visible: Option<bool>,
    /// New lock state.
    pub locked: Option<bool>,
    /// Replacement text content.
    pub text_content: Option<String>,
    /// New text font size and weight.
    pub text_style: Option<TextStyle>,
}

impl OpenPencilApi {
    /// Creates a node of `kind` on the current page and selects it.
    pub fn create_node(&mut self, kind: NodeKind) -> Result<NodeId, ApiError> {
        Ok(self.editor.create_node(kind)?)
    }

    /// Creates a node of `kind` under `parent` and selects it.
    pub fn create_node_in(
        &mut self,
        parent: NodeId,
        kind: NodeKind,
        name: impl Into<String>,
    ) -> Result<NodeId, ApiError> {
        Ok(self.editor.create_node_in(parent, kind, name.into())?)
    }

    /// Creates a shape with default styling on the current page.
    pub fn create_shape(&mut self, kind: NodeKind, rect: Rect) -> Result<NodeId, ApiError> {
        Ok(self.editor.add_shape(kind, rect)?)
    }

    /// Creates a shape with default styling inside `parent`.
    pub fn create_shape_in(
        &mut self,
        parent: NodeId,
        kind: NodeKind,
        rect: Rect,
    ) -> Result<NodeId, ApiError> {
        Ok(self.editor.add_shape_in(parent, kind, rect)?)
    }

    /// Returns a live node.
    pub fn node(&self, id: NodeId) -> Result<&Node, ApiError> {
        self.document()
            .get(id)
            .ok_or_else(|| DocumentError::NodeNotFound(id).into())
    }

    /// Iterates over all live nodes in arena order.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.document().nodes()
    }

    /// Returns the ordered child identifiers of a live node.
    pub fn children(&self, id: NodeId) -> Result<&[NodeId], ApiError> {
        self.document()
            .children(id)
            .ok_or_else(|| DocumentError::NodeNotFound(id).into())
    }

    /// Applies a partial update to one node.
    pub fn update_node(&mut self, id: NodeId, update: NodeUpdate) -> Result<(), ApiError> {
        let NodeUpdate {
            name,
            x,
            y,
            width,
            height,
            opacity,
            fills,
            strokes,
            rotation,
            corner_radius,
            visible,
            locked,
            text_content,
            text_style,
        } = update;
        if let Some(name) = name {
            self.editor.rename_node(id, name)?;
        }
        if x.is_some() || y.is_some() {
            let current = self.node(id)?.transform;
            self.editor
                .move_node_to(id, x.unwrap_or(current.x), y.unwrap_or(current.y))?;
        }
        if width.is_some() || height.is_some() {
            let current = self.node(id)?.transform;
            self.editor.resize_node(
                id,
                width.unwrap_or(current.width),
                height.unwrap_or(current.height),
            )?;
        }
        if let Some(opacity) = opacity {
            self.editor.set_node_opacity(id, opacity)?;
        }
        if let Some(fills) = fills {
            self.editor.set_node_fills(id, fills)?;
        }
        if let Some(strokes) = strokes {
            self.editor.set_node_strokes(id, strokes)?;
        }
        if let Some(rotation) = rotation {
            self.editor.set_node_rotation(id, rotation)?;
        }
        if let Some(corner_radius) = corner_radius {
            self.editor.set_node_corner_radius(id, corner_radius)?;
        }
        if let Some(visible) = visible {
            self.editor.set_node_visible(id, visible)?;
        }
        if let Some(locked) = locked {
            self.editor.set_node_locked(id, locked)?;
        }
        if let Some(text_content) = text_content {
            self.editor.set_node_text_content(id, text_content)?;
        }
        if let Some(text_style) = text_style {
            self.editor
                .set_node_text_style(id, text_style.font_size, text_style.font_weight)?;
        }
        Ok(())
    }

    /// Deletes one node and its subtree, returning the deleted node count.
    pub fn delete_node(&mut self, id: NodeId) -> Result<usize, ApiError> {
        self.editor.select_single(id)?;
        Ok(self.editor.delete_selection()?)
    }

    /// Deletes the given top-level nodes and returns the deleted node count.
    pub fn delete_nodes(&mut self, ids: &[NodeId]) -> Result<usize, ApiError> {
        self.editor.select(ids)?;
        Ok(self.editor.delete_selection()?)
    }

    /// Deletes the current selection and returns the deleted node count.
    pub fn delete_selection(&mut self) -> Result<usize, ApiError> {
        Ok(self.editor.delete_selection()?)
    }

    /// Duplicates one node with the editor's default offset and selects the copy.
    pub fn duplicate_node(&mut self, id: NodeId) -> Result<NodeId, ApiError> {
        self.duplicate_node_with_offset(id, open_pencil_editor::Editor::DUPLICATE_OFFSET)
    }

    /// Duplicates one node with an offset and selects the copy.
    pub fn duplicate_node_with_offset(
        &mut self,
        id: NodeId,
        offset: f32,
    ) -> Result<NodeId, ApiError> {
        self.editor.select_single(id)?;
        let mut copies = self.editor.duplicate_selection_with_offset(offset)?;
        copies
            .pop()
            .ok_or(ApiError::Editor(EditorError::EmptySelection))
    }

    /// Duplicates the current selection with the default offset.
    pub fn duplicate_selection(&mut self) -> Result<Vec<NodeId>, ApiError> {
        Ok(self.editor.duplicate_selection()?)
    }

    /// Moves a node to a final index within its parent.
    pub fn reorder_node(&mut self, id: NodeId, index: usize) -> Result<(), ApiError> {
        Ok(self.editor.reorder_node(id, index)?)
    }

    /// Brings a node to the front of its parent.
    pub fn bring_node_to_front(&mut self, id: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.bring_node_to_front(id)?)
    }

    /// Sends a node to the back of its parent.
    pub fn send_node_to_back(&mut self, id: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.send_node_to_back(id)?)
    }

    /// Moves a node under a new parent at a final child index.
    pub fn reparent_node(
        &mut self,
        id: NodeId,
        parent: NodeId,
        index: usize,
    ) -> Result<(), ApiError> {
        Ok(self.editor.reparent_node(id, parent, index)?)
    }

    /// Moves a node by a parent-relative delta.
    pub fn move_node_by(&mut self, id: NodeId, dx: f32, dy: f32) -> Result<(), ApiError> {
        Ok(self.editor.move_node_by(id, dx, dy)?)
    }

    /// Moves a node to a parent-relative position.
    pub fn move_node_to(&mut self, id: NodeId, x: f32, y: f32) -> Result<(), ApiError> {
        Ok(self.editor.move_node_to(id, x, y)?)
    }

    /// Resizes a node.
    pub fn resize_node(&mut self, id: NodeId, width: f32, height: f32) -> Result<(), ApiError> {
        Ok(self.editor.resize_node(id, width, height)?)
    }

    /// Groups the current top-level selection.
    pub fn group_selection(&mut self) -> Result<Option<NodeId>, ApiError> {
        Ok(self.editor.group_selection()?)
    }

    /// Selects `ids` and groups them.
    pub fn group_nodes(&mut self, ids: &[NodeId]) -> Result<Option<NodeId>, ApiError> {
        self.editor.select(ids)?;
        self.group_selection()
    }

    /// Ungroups every selected group and returns the released children.
    pub fn ungroup_selection(&mut self) -> Result<Vec<NodeId>, ApiError> {
        Ok(self.editor.ungroup_selection()?)
    }

    /// Selects `ids` and ungroups every group among them.
    pub fn ungroup_nodes(&mut self, ids: &[NodeId]) -> Result<Vec<NodeId>, ApiError> {
        self.editor.select(ids)?;
        self.ungroup_selection()
    }

    /// Returns the current selection slice.
    #[must_use]
    pub fn selection(&self) -> &[NodeId] {
        self.editor.selection()
    }

    /// Returns the most recently selected node.
    #[must_use]
    pub fn primary_selection(&self) -> Option<NodeId> {
        self.editor.primary_selection()
    }

    /// Replaces the selection with validated node identifiers.
    pub fn select(&mut self, ids: &[NodeId]) -> Result<(), ApiError> {
        Ok(self.editor.select(ids)?)
    }

    /// Selects a single node.
    pub fn select_single(&mut self, id: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.select_single(id)?)
    }

    /// Clears the selection.
    pub fn select_none(&mut self) {
        self.editor.select_none();
    }

    /// Selects all top-level nodes on the current page.
    pub fn select_all(&mut self) -> Result<(), ApiError> {
        Ok(self.editor.select_all()?)
    }

    /// Replaces the selection with the children of the selected containers.
    pub fn select_children(&mut self) {
        self.editor.select_children();
    }

    /// Replaces the selection with the parents of the selected nodes.
    pub fn select_parent(&mut self) {
        self.editor.select_parent();
    }

    /// Replaces the selection with all siblings of the selected nodes.
    pub fn select_siblings(&mut self) {
        self.editor.select_siblings();
    }
}
