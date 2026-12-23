//! Single-operation convenience wrappers on [`Document`].

use std::sync::Arc;

use smol_str::SmolStr;

use crate::{
    AutoLayout, BlendMode, ChangeSet, CornerRadii, Document, DocumentError, Effect, MaskType,
    NodeId, NodeKind, Paint, SourceMetadata, Stroke, TextPayload, Transform,
};

impl Document {
    /// Creates a page and commits the transaction.
    pub fn create_page(
        &mut self,
        name: impl Into<SmolStr>,
    ) -> Result<(NodeId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_page(name)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Creates a node and commits the transaction.
    pub fn create_node(
        &mut self,
        parent: Option<NodeId>,
        kind: NodeKind,
        name: impl Into<SmolStr>,
    ) -> Result<(NodeId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_node(parent, kind, name)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Deletes a subtree and commits the transaction.
    pub fn delete_subtree(&mut self, id: NodeId) -> Result<(usize, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let count = tx.delete_subtree(id)?;
        let changes = tx.commit()?;
        Ok((count, changes))
    }

    /// Deletes a page and commits the transaction.
    pub fn delete_page(&mut self, page: NodeId) -> Result<(usize, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let count = tx.delete_page(page)?;
        let changes = tx.commit()?;
        Ok((count, changes))
    }

    /// Clones a subtree and commits the transaction.
    pub fn clone_subtree(
        &mut self,
        source: NodeId,
        parent: Option<NodeId>,
        index: Option<u32>,
    ) -> Result<(NodeId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.clone_subtree(source, parent, index)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Reparents a node and commits the transaction.
    pub fn reparent(
        &mut self,
        id: NodeId,
        new_parent: NodeId,
        index: usize,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.reparent(id, new_parent, index)?;
        tx.commit()
    }

    /// Reorders a node and commits the transaction.
    pub fn reorder(&mut self, id: NodeId, index: usize) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.reorder(id, index)?;
        tx.commit()
    }

    /// Moves a page root to a new final index and commits the transaction.
    pub fn move_page(&mut self, page: NodeId, index: usize) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.move_page(page, index)?;
        tx.commit()
    }

    /// Renames a node and commits the transaction.
    pub fn rename(
        &mut self,
        id: NodeId,
        name: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.rename(id, name)?;
        tx.commit()
    }

    /// Moves a node and commits the transaction.
    pub fn move_by(&mut self, id: NodeId, dx: f32, dy: f32) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.move_by(id, dx, dy)?;
        tx.commit()
    }

    /// Moves a node to a position and commits the transaction.
    pub fn move_to(&mut self, id: NodeId, x: f32, y: f32) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.move_to(id, x, y)?;
        tx.commit()
    }

    /// Resizes a node and commits the transaction.
    pub fn resize(
        &mut self,
        id: NodeId,
        width: f32,
        height: f32,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.resize(id, width, height)?;
        tx.commit()
    }

    /// Sets transforms and commits the transaction.
    pub fn set_transform(
        &mut self,
        id: NodeId,
        transform: Transform,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_transform(id, transform)?;
        tx.commit()
    }

    /// Sets visibility and commits the transaction.
    pub fn set_visible(&mut self, id: NodeId, visible: bool) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_visible(id, visible)?;
        tx.commit()
    }

    /// Sets lock state and commits the transaction.
    pub fn set_locked(&mut self, id: NodeId, locked: bool) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_locked(id, locked)?;
        tx.commit()
    }

    /// Sets fills and commits the transaction.
    pub fn set_fills(&mut self, id: NodeId, fills: Vec<Paint>) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_fills(id, fills)?;
        tx.commit()
    }

    /// Sets text content and commits the transaction.
    pub fn set_text_content(
        &mut self,
        id: NodeId,
        content: impl Into<Arc<str>>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_text_content(id, content)?;
        tx.commit()
    }

    /// Brings a node to the front of its parent and commits the transaction.
    pub fn bring_to_front(&mut self, id: NodeId) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.bring_to_front(id)?;
        tx.commit()
    }

    /// Sends a node to the back of its parent and commits the transaction.
    pub fn send_to_back(&mut self, id: NodeId) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.send_to_back(id)?;
        tx.commit()
    }

    /// Sets opacity and commits the transaction.
    pub fn set_opacity(&mut self, id: NodeId, opacity: f32) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_opacity(id, opacity)?;
        tx.commit()
    }

    /// Sets the blend mode and commits the transaction.
    pub fn set_blend_mode(
        &mut self,
        id: NodeId,
        mode: BlendMode,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_blend_mode(id, mode)?;
        tx.commit()
    }

    /// Sets whether the node masks its following siblings and commits the transaction.
    pub fn set_is_mask(&mut self, id: NodeId, is_mask: bool) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_is_mask(id, is_mask)?;
        tx.commit()
    }

    /// Sets the mask type and commits the transaction.
    pub fn set_mask_type(
        &mut self,
        id: NodeId,
        mask_type: MaskType,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_mask_type(id, mask_type)?;
        tx.commit()
    }

    /// Sets corner radii and commits the transaction.
    pub fn set_corner_radius(
        &mut self,
        id: NodeId,
        radius: CornerRadii,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_corner_radius(id, radius)?;
        tx.commit()
    }

    /// Sets strokes and commits the transaction.
    pub fn set_strokes(
        &mut self,
        id: NodeId,
        strokes: Vec<Stroke>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_strokes(id, strokes)?;
        tx.commit()
    }

    /// Sets effects and commits the transaction.
    pub fn set_effects(
        &mut self,
        id: NodeId,
        effects: Vec<Effect>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_effects(id, effects)?;
        tx.commit()
    }

    /// Sets the text payload and commits the transaction.
    pub fn set_text(&mut self, id: NodeId, text: TextPayload) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_text(id, text)?;
        tx.commit()
    }

    /// Sets auto layout and commits the transaction.
    pub fn set_layout(
        &mut self,
        id: NodeId,
        layout: AutoLayout,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_layout(id, layout)?;
        tx.commit()
    }

    /// Sets the clip-content flag and commits the transaction.
    pub fn set_clip_content(&mut self, id: NodeId, clip: bool) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_clip_content(id, clip)?;
        tx.commit()
    }

    /// Sets the component reference and commits the transaction.
    pub fn set_component_id(
        &mut self,
        id: NodeId,
        component: Option<NodeId>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_component_id(id, component)?;
        tx.commit()
    }

    /// Sets the component set reference and commits the transaction.
    pub fn set_component_set_id(
        &mut self,
        id: NodeId,
        component_set: Option<NodeId>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_component_set_id(id, component_set)?;
        tx.commit()
    }

    /// Sets a plugin value and commits the transaction.
    pub fn set_plugin_value(
        &mut self,
        id: NodeId,
        key: impl Into<SmolStr>,
        value: crate::DataValue,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_plugin_value(id, key, value)?;
        tx.commit()
    }

    /// Removes a plugin value and commits the transaction.
    pub fn remove_plugin_value(
        &mut self,
        id: NodeId,
        key: &str,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.remove_plugin_value(id, key)?;
        tx.commit()
    }

    /// Sets source metadata and commits the transaction.
    pub fn set_source(
        &mut self,
        id: NodeId,
        source: Option<SourceMetadata>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_source(id, source)?;
        tx.commit()
    }
}
