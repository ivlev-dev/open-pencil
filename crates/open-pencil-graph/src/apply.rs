//! Atomic application and reversion of document change sets.

use crate::{Change, ChangeSet, Document, DocumentError, Node, NodeId};

impl Document {
    /// Applies a change set atomically.
    ///
    /// On failure every change applied before the failure is reverted.
    pub fn apply(&mut self, changes: &ChangeSet) -> Result<(), DocumentError> {
        self.apply_raw(&changes.changes)?;
        if !changes.is_empty() {
            self.revision = self.revision.saturating_add(1);
        }
        Ok(())
    }

    /// Reverts a change set atomically by applying it in reverse.
    pub fn revert(&mut self, changes: &ChangeSet) -> Result<(), DocumentError> {
        self.revert_raw(&changes.changes)?;
        if !changes.is_empty() {
            self.revision = self.revision.saturating_add(1);
        }
        Ok(())
    }

    pub(crate) fn apply_raw(&mut self, changes: &[Change]) -> Result<(), DocumentError> {
        for (index, change) in changes.iter().enumerate() {
            if let Err(error) = self.apply_change(change) {
                for previous in changes[..index].iter().rev() {
                    self.revert_change(previous).map_err(|rollback| {
                        DocumentError::AtomicUpdateFailed(format!(
                            "{error}; rollback failed: {rollback}"
                        ))
                    })?;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn revert_raw(&mut self, changes: &[Change]) -> Result<(), DocumentError> {
        for (offset, change) in changes.iter().rev().enumerate() {
            if let Err(error) = self.revert_change(change) {
                for reverted in changes.iter().rev().take(offset).rev() {
                    self.apply_change(reverted).map_err(|rollback| {
                        DocumentError::AtomicUpdateFailed(format!(
                            "{error}; rollback failed: {rollback}"
                        ))
                    })?;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn index_from_u32(
        value: u32,
        context_parent: Option<NodeId>,
    ) -> Result<usize, DocumentError> {
        usize::try_from(value).map_err(|_| DocumentError::InvalidChildIndex {
            parent: context_parent.unwrap_or(NodeId::new(0, 0)),
            index: usize::MAX,
            len: 0,
        })
    }

    pub(crate) fn u32_from_usize(value: usize) -> Result<u32, DocumentError> {
        u32::try_from(value).map_err(|_| DocumentError::InvalidValue {
            field: "index",
            reason: "index exceeds u32 range".to_owned(),
        })
    }

    fn apply_change(&mut self, change: &Change) -> Result<(), DocumentError> {
        match change {
            Change::Created {
                node,
                parent,
                index,
            } => self.apply_created(node, *parent, *index),
            Change::DeletedSubtree {
                root,
                parent,
                index,
                nodes,
            } => self.apply_deleted(*root, *parent, *index, nodes),
            Change::Field(field) => {
                let node = self
                    .arena
                    .get_mut(field.node)
                    .ok_or(DocumentError::NodeNotFound(field.node))?;
                if !field.before.matches(node) {
                    return Err(DocumentError::ChangeMismatch {
                        node: field.node,
                        reason: format!("expected before value for field {}", field.before.name()),
                    });
                }
                field.after.apply(node);
                if !node.is_valid() {
                    return Err(DocumentError::ChangeMismatch {
                        node: field.node,
                        reason: format!("change produced an invalid {}", field.after.name()),
                    });
                }
                Ok(())
            }
            Change::Reparented {
                node,
                before_parent,
                before_index,
                after_parent,
                after_index,
            } => self.apply_reparent(
                *node,
                *before_parent,
                *before_index,
                *after_parent,
                *after_index,
            ),
            Change::PageReordered {
                page,
                before_index,
                after_index,
            } => self.apply_page_reorder(
                *page,
                Self::index_from_u32(*before_index, None)?,
                Self::index_from_u32(*after_index, None)?,
            ),
            Change::VariableCollectionCreated { collection } => {
                if self.variable_collections.contains_key(&collection.id) {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable collection {} already exists", collection.id),
                    });
                }
                self.variable_collections
                    .insert(collection.id.clone(), (**collection).clone());
                Ok(())
            }
            Change::VariableCollectionDeleted {
                collection,
                variables,
            } => {
                let Some(current) = self.variable_collections.get(&collection.id) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable collection {} does not exist", collection.id),
                    });
                };
                if current != collection.as_ref() {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "variable collection {} does not match deleted snapshot",
                            collection.id
                        ),
                    });
                }
                self.variable_collections.remove(&collection.id);
                for variable in variables {
                    self.variables.remove(&variable.id);
                }
                Ok(())
            }
            Change::VariableCollectionUpdated { before, after } => {
                let Some(current) = self.variable_collections.get(&before.id) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable collection {} does not exist", before.id),
                    });
                };
                if current != before.as_ref() {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "variable collection {} does not match before snapshot",
                            before.id
                        ),
                    });
                }
                self.variable_collections
                    .insert(after.id.clone(), (**after).clone());
                Ok(())
            }
            Change::VariableCreated { variable } => {
                if self.variables.contains_key(&variable.id) {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} already exists", variable.id),
                    });
                }
                self.variables
                    .insert(variable.id.clone(), (**variable).clone());
                Ok(())
            }
            Change::VariableDeleted { variable } => {
                let Some(current) = self.variables.get(&variable.id) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} does not exist", variable.id),
                    });
                };
                if current != variable.as_ref() {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} does not match deleted snapshot", variable.id),
                    });
                }
                self.variables.remove(&variable.id);
                Ok(())
            }
            Change::VariableUpdated { before, after } => {
                let Some(current) = self.variables.get(&before.id) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} does not exist", before.id),
                    });
                };
                if current != before.as_ref() {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} does not match before snapshot", before.id),
                    });
                }
                self.variables.insert(after.id.clone(), (**after).clone());
                Ok(())
            }
            Change::ActiveModesChanged { before, after } => {
                if self.active_modes != *before {
                    return Err(DocumentError::Invariant {
                        reason: "active variable modes do not match before snapshot".to_owned(),
                    });
                }
                self.active_modes = after.clone();
                Ok(())
            }
        }
    }

    fn revert_change(&mut self, change: &Change) -> Result<(), DocumentError> {
        match change {
            Change::Created {
                node,
                parent,
                index,
            } => self.revert_created(node.id, *parent, *index),
            Change::DeletedSubtree {
                root,
                parent,
                index,
                nodes,
            } => self.revert_deleted(*root, *parent, *index, nodes),
            Change::Field(field) => {
                let node = self
                    .arena
                    .get_mut(field.node)
                    .ok_or(DocumentError::NodeNotFound(field.node))?;
                if !field.after.matches(node) {
                    return Err(DocumentError::ChangeMismatch {
                        node: field.node,
                        reason: format!("expected after value for field {}", field.after.name()),
                    });
                }
                field.before.apply(node);
                if !node.is_valid() {
                    return Err(DocumentError::ChangeMismatch {
                        node: field.node,
                        reason: format!("revert produced an invalid {}", field.before.name()),
                    });
                }
                Ok(())
            }
            Change::Reparented {
                node,
                before_parent,
                before_index,
                after_parent,
                after_index,
            } => self.apply_reparent(
                *node,
                *after_parent,
                *after_index,
                *before_parent,
                *before_index,
            ),
            Change::PageReordered {
                page,
                before_index,
                after_index,
            } => self.apply_page_reorder(
                *page,
                Self::index_from_u32(*after_index, None)?,
                Self::index_from_u32(*before_index, None)?,
            ),
            Change::VariableCollectionCreated { collection } => {
                self.variable_collections.remove(&collection.id);
                Ok(())
            }
            Change::VariableCollectionDeleted {
                collection,
                variables,
            } => {
                if self.variable_collections.contains_key(&collection.id) {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable collection {} already exists", collection.id),
                    });
                }
                for variable in variables {
                    if self.variables.contains_key(&variable.id) {
                        return Err(DocumentError::Invariant {
                            reason: format!("variable {} already exists", variable.id),
                        });
                    }
                }
                self.variable_collections
                    .insert(collection.id.clone(), (**collection).clone());
                for variable in variables {
                    self.variables.insert(variable.id.clone(), variable.clone());
                }
                Ok(())
            }
            Change::VariableCollectionUpdated { before, after } => {
                let Some(current) = self.variable_collections.get(&after.id) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable collection {} does not exist", after.id),
                    });
                };
                if current != after.as_ref() {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "variable collection {} does not match after snapshot",
                            after.id
                        ),
                    });
                }
                self.variable_collections
                    .insert(before.id.clone(), (**before).clone());
                Ok(())
            }
            Change::VariableCreated { variable } => {
                self.variables.remove(&variable.id);
                Ok(())
            }
            Change::VariableDeleted { variable } => {
                if self.variables.contains_key(&variable.id) {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} already exists", variable.id),
                    });
                }
                self.variables
                    .insert(variable.id.clone(), (**variable).clone());
                Ok(())
            }
            Change::VariableUpdated { before, after } => {
                let Some(current) = self.variables.get(&after.id) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} does not exist", after.id),
                    });
                };
                if current != after.as_ref() {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {} does not match after snapshot", after.id),
                    });
                }
                self.variables.insert(before.id.clone(), (**before).clone());
                Ok(())
            }
            Change::ActiveModesChanged { before, after } => {
                if self.active_modes != *after {
                    return Err(DocumentError::Invariant {
                        reason: "active variable modes do not match after snapshot".to_owned(),
                    });
                }
                self.active_modes = before.clone();
                Ok(())
            }
        }
    }

    fn apply_created(
        &mut self,
        node: &Node,
        parent: Option<NodeId>,
        index: u32,
    ) -> Result<(), DocumentError> {
        if self.arena.contains(node.id) {
            return Err(DocumentError::DuplicateNode(node.id));
        }
        match parent {
            None => {
                if !node.kind.is_page() {
                    return Err(DocumentError::InvalidRootKind(node.kind));
                }
                if node.parent.is_some() || !node.children.is_empty() {
                    return Err(DocumentError::ChangeMismatch {
                        node: node.id,
                        reason: "created page snapshot must be a childless root".to_owned(),
                    });
                }
                let index = Self::index_from_u32(index, None)?;
                if index > self.pages.len() {
                    return Err(DocumentError::InvalidChildIndex {
                        parent: node.id,
                        index,
                        len: self.pages.len(),
                    });
                }
                if self.pages.contains(&node.id) {
                    return Err(DocumentError::DuplicateNode(node.id));
                }
                self.arena.restore(node.clone())?;
                self.pages.insert(index, node.id);
                Ok(())
            }
            Some(parent_id) => {
                if node.kind.is_page() {
                    return Err(DocumentError::CannotNestPage);
                }
                let index = Self::index_from_u32(index, Some(parent_id))?;
                let parent_node = self
                    .arena
                    .get(parent_id)
                    .ok_or(DocumentError::NodeNotFound(parent_id))?;
                if !parent_node.kind.can_have_children() {
                    return Err(DocumentError::NotAContainer {
                        node: parent_id,
                        kind: parent_node.kind,
                    });
                }
                if index > parent_node.children.len() {
                    return Err(DocumentError::InvalidChildIndex {
                        parent: parent_id,
                        index,
                        len: parent_node.children.len(),
                    });
                }
                if node.parent != Some(parent_id) || !node.children.is_empty() {
                    return Err(DocumentError::ChangeMismatch {
                        node: node.id,
                        reason: "created node snapshot does not match its parent".to_owned(),
                    });
                }
                self.arena.restore(node.clone())?;
                let parent_node = self.node_mut(parent_id)?;
                parent_node.children.insert(index, node.id);
                Ok(())
            }
        }
    }

    fn revert_created(
        &mut self,
        id: NodeId,
        parent: Option<NodeId>,
        index: u32,
    ) -> Result<(), DocumentError> {
        let node = self.arena.get(id).ok_or(DocumentError::NodeNotFound(id))?;
        if !node.children.is_empty() {
            return Err(DocumentError::ChangeMismatch {
                node: id,
                reason: "cannot undo creation while node still has children".to_owned(),
            });
        }
        let index = Self::index_from_u32(index, parent)?;
        match parent {
            None => {
                if self.pages.len() <= 1 {
                    return Err(DocumentError::CannotDeleteLastPage);
                }
                let actual = self.pages.get(index).copied();
                if actual != Some(id) {
                    return Err(DocumentError::ChangeMismatch {
                        node: id,
                        reason: "page list does not match created change".to_owned(),
                    });
                }
                self.pages.remove(index);
            }
            Some(parent_id) => {
                let parent_node = self.node_mut(parent_id)?;
                let actual = parent_node.children.get(index).copied();
                if actual != Some(id) {
                    return Err(DocumentError::ChangeMismatch {
                        node: id,
                        reason: "parent child list does not match created change".to_owned(),
                    });
                }
                parent_node.children.remove(index);
            }
        }
        self.arena.remove(id).map(|_| ())
    }

    fn apply_deleted(
        &mut self,
        root: NodeId,
        parent: Option<NodeId>,
        index: u32,
        nodes: &[Node],
    ) -> Result<(), DocumentError> {
        if !nodes.iter().any(|node| node.id == root) {
            return Err(DocumentError::ChangeMismatch {
                node: root,
                reason: "deleted subtree snapshot is missing its root".to_owned(),
            });
        }
        let index = Self::index_from_u32(index, parent)?;
        match parent {
            None => {
                if self.pages.len() <= 1 {
                    return Err(DocumentError::CannotDeleteLastPage);
                }
                let actual = self.pages.get(index).copied();
                if actual != Some(root) {
                    return Err(DocumentError::ChangeMismatch {
                        node: root,
                        reason: "page list does not match deleted change".to_owned(),
                    });
                }
                self.pages.remove(index);
            }
            Some(parent_id) => {
                let parent_node = self.node_mut(parent_id)?;
                let actual = parent_node.children.get(index).copied();
                if actual != Some(root) {
                    return Err(DocumentError::ChangeMismatch {
                        node: root,
                        reason: "parent child list does not match deleted change".to_owned(),
                    });
                }
                parent_node.children.remove(index);
            }
        }
        for node in nodes {
            self.arena.remove(node.id)?;
        }
        Ok(())
    }

    fn revert_deleted(
        &mut self,
        root: NodeId,
        parent: Option<NodeId>,
        index: u32,
        nodes: &[Node],
    ) -> Result<(), DocumentError> {
        for node in nodes {
            if self.arena.contains(node.id) {
                return Err(DocumentError::DuplicateNode(node.id));
            }
        }
        for node in nodes {
            self.arena.restore(node.clone())?;
        }
        let index = Self::index_from_u32(index, parent)?;
        match parent {
            None => {
                if index > self.pages.len() {
                    return Err(DocumentError::InvalidChildIndex {
                        parent: root,
                        index,
                        len: self.pages.len(),
                    });
                }
                self.pages.insert(index, root);
            }
            Some(parent_id) => {
                let parent_node = self.node_mut(parent_id)?;
                if index > parent_node.children.len() {
                    return Err(DocumentError::InvalidChildIndex {
                        parent: parent_id,
                        index,
                        len: parent_node.children.len(),
                    });
                }
                parent_node.children.insert(index, root);
            }
        }
        Ok(())
    }

    fn apply_page_reorder(
        &mut self,
        page: NodeId,
        from_index: usize,
        to_index: usize,
    ) -> Result<(), DocumentError> {
        let len = self.pages.len();
        if from_index >= len {
            return Err(DocumentError::InvalidChildIndex {
                parent: page,
                index: from_index,
                len,
            });
        }
        if to_index >= len {
            return Err(DocumentError::InvalidChildIndex {
                parent: page,
                index: to_index,
                len,
            });
        }
        if self.pages.get(from_index).copied() != Some(page) {
            return Err(DocumentError::ChangeMismatch {
                node: page,
                reason: "page list does not match reorder change".to_owned(),
            });
        }
        let moved = self.pages.remove(from_index);
        self.pages.insert(to_index, moved);
        Ok(())
    }

    fn apply_reparent(
        &mut self,
        node: NodeId,
        from_parent: NodeId,
        from_index: u32,
        to_parent: NodeId,
        to_index: u32,
    ) -> Result<(), DocumentError> {
        if node == to_parent || self.is_ancestor(node, to_parent) {
            return Err(DocumentError::CycleDetected {
                node,
                new_parent: to_parent,
            });
        }
        {
            let moving = self
                .arena
                .get(node)
                .ok_or(DocumentError::NodeNotFound(node))?;
            if moving.parent != Some(from_parent) {
                return Err(DocumentError::ChangeMismatch {
                    node,
                    reason: "node parent does not match reparent change".to_owned(),
                });
            }
            let from = self
                .arena
                .get(from_parent)
                .ok_or(DocumentError::NodeNotFound(from_parent))?;
            let from_index = Self::index_from_u32(from_index, Some(from_parent))?;
            if from.children.get(from_index).copied() != Some(node) {
                return Err(DocumentError::ChangeMismatch {
                    node,
                    reason: "node index does not match reparent change".to_owned(),
                });
            }
            let to = self
                .arena
                .get(to_parent)
                .ok_or(DocumentError::NodeNotFound(to_parent))?;
            if !to.kind.can_have_children() {
                return Err(DocumentError::NotAContainer {
                    node: to_parent,
                    kind: to.kind,
                });
            }
            if moving.kind.is_page() {
                return Err(DocumentError::CannotReparentPage(node));
            }
        }
        let from_index = Self::index_from_u32(from_index, Some(from_parent))?;
        let to_index = Self::index_from_u32(to_index, Some(to_parent))?;
        let mut target_len = self
            .arena
            .get(to_parent)
            .ok_or(DocumentError::NodeNotFound(to_parent))?
            .children
            .len();
        if from_parent == to_parent {
            target_len = target_len.saturating_sub(1);
        }
        if to_index > target_len {
            return Err(DocumentError::InvalidChildIndex {
                parent: to_parent,
                index: to_index,
                len: target_len,
            });
        }
        let from_node = self.node_mut(from_parent)?;
        if from_index >= from_node.children.len() || from_node.children[from_index] != node {
            return Err(DocumentError::ChangeMismatch {
                node,
                reason: "child index changed during reparent".to_owned(),
            });
        }
        from_node.children.remove(from_index);
        let to_node = self.node_mut(to_parent)?;
        to_node.children.insert(to_index, node);
        let moving = self.node_mut(node)?;
        moving.parent = Some(to_parent);
        Ok(())
    }
}
