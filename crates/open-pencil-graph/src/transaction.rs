//! Transactional document mutations that record reversible changes.

use std::collections::BTreeSet;

use smol_str::SmolStr;

use crate::{
    Change, ChangeSet, Document, DocumentError, FieldChange, InstanceOverrides, Node, NodeField,
    NodeId, NodeKind, instances::captures_instance_field,
};

/// An atomic mutation session over a [`Document`].
///
/// Every successful mutation records a reversible [`Change`]. Calling [`Transaction::commit`]
/// finalizes the batch and returns its [`ChangeSet`]; calling [`Transaction::rollback`] or
/// dropping the transaction reverts everything recorded so far.
pub struct Transaction<'a> {
    pub(crate) doc: &'a mut Document,
    pub(crate) changes: Vec<Change>,
    pub(crate) finished: bool,
    pub(crate) dirty_components: BTreeSet<NodeId>,
}

impl<'a> Transaction<'a> {
    pub(crate) fn new(doc: &'a mut Document) -> Self {
        Self {
            doc,
            changes: Vec::new(),
            finished: false,
            dirty_components: BTreeSet::new(),
        }
    }

    /// Read-only access to the document while the transaction is open.
    #[must_use]
    pub fn document(&self) -> &Document {
        self.doc
    }

    /// Pending changes recorded in this transaction.
    #[must_use]
    pub fn pending_changes(&self) -> &[Change] {
        &self.changes
    }

    /// Whether the transaction recorded no changes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Commits the transaction and returns its change set.
    pub fn commit(mut self) -> Result<ChangeSet, DocumentError> {
        if let Err(error) = self.flush_dirty_instance_syncs() {
            let rollback = self.rollback_recorded();
            return Err(match rollback {
                Ok(()) => error,
                Err(rollback) => DocumentError::AtomicUpdateFailed(format!(
                    "{error}; rollback failed: {rollback}"
                )),
            });
        }
        self.finished = true;
        let changes = std::mem::take(&mut self.changes);
        if !changes.is_empty() {
            self.doc.revision = self.doc.revision.saturating_add(1);
        }
        Ok(ChangeSet::from_changes(changes))
    }

    /// Rolls back every change recorded by the transaction.
    pub fn rollback(mut self) -> Result<(), DocumentError> {
        self.rollback_recorded()
    }

    fn rollback_recorded(&mut self) -> Result<(), DocumentError> {
        self.dirty_components.clear();
        if self.changes.is_empty() {
            self.finished = true;
            return Ok(());
        }
        self.doc.revert_raw(&self.changes)?;
        self.changes.clear();
        self.finished = true;
        Ok(())
    }

    pub(crate) fn mark_component_ancestors_dirty(&mut self, id: NodeId) {
        let mut current = Some(id);
        let mut steps = 0usize;
        let limit = self.doc.node_count().saturating_add(1);
        while let Some(node_id) = current {
            if steps > limit {
                break;
            }
            let Some(node) = self.doc.get(node_id) else {
                break;
            };
            match node.kind {
                NodeKind::Component => {
                    self.dirty_components.insert(node_id);
                }
                NodeKind::ComponentSet => {
                    let children = node.children.clone();
                    for child in children {
                        if self
                            .doc
                            .get(child)
                            .is_some_and(|candidate| candidate.kind == NodeKind::Component)
                        {
                            self.dirty_components.insert(child);
                        }
                    }
                }
                _ => {}
            }
            current = node.parent;
            steps += 1;
        }
    }

    fn flush_dirty_instance_syncs(&mut self) -> Result<(), DocumentError> {
        let max_iterations = self.doc.node_count().saturating_mul(4).saturating_add(16);
        let mut iterations = 0usize;
        while !self.dirty_components.is_empty() {
            if iterations >= max_iterations {
                return Err(DocumentError::Invariant {
                    reason: "component instance synchronization did not converge".to_owned(),
                });
            }
            iterations += 1;
            let dirty = std::mem::take(&mut self.dirty_components);
            for component_id in dirty {
                let Some(component) = self.doc.get(component_id) else {
                    continue;
                };
                if component.kind != NodeKind::Component {
                    continue;
                }
                let instances: Vec<NodeId> = self
                    .doc
                    .nodes()
                    .filter(|node| {
                        node.kind == NodeKind::Instance && node.component_id == Some(component_id)
                    })
                    .map(|node| node.id)
                    .collect();
                for instance in instances {
                    if self.doc.is_ancestor(component_id, instance) {
                        continue;
                    }
                    if self
                        .doc
                        .get(instance)
                        .is_some_and(|node| node.kind == NodeKind::Instance)
                    {
                        self.rebuild_instance(instance)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn record_field(
        &mut self,
        id: NodeId,
        before: NodeField,
        after: NodeField,
    ) -> Result<(), DocumentError> {
        if before == after {
            return Ok(());
        }
        let plan = self.plan_instance_override(id, &after)?;
        self.changes.push(Change::Field(FieldChange {
            node: id,
            before,
            after,
        }));
        self.mark_component_ancestors_dirty(id);
        if let Some((instance_id, before_overrides, after_overrides)) = plan {
            self.doc.node_mut(instance_id)?.instance_overrides = after_overrides.clone();
            self.changes.push(Change::Field(FieldChange {
                node: instance_id,
                before: NodeField::InstanceOverrides(before_overrides),
                after: NodeField::InstanceOverrides(after_overrides),
            }));
        }
        Ok(())
    }

    pub(crate) fn record_raw_field(
        &mut self,
        id: NodeId,
        before: NodeField,
        after: NodeField,
    ) -> Result<(), DocumentError> {
        if before == after {
            return Ok(());
        }
        self.changes.push(Change::Field(FieldChange {
            node: id,
            before,
            after,
        }));
        Ok(())
    }

    fn plan_instance_override(
        &self,
        id: NodeId,
        field: &NodeField,
    ) -> Result<Option<(NodeId, InstanceOverrides, InstanceOverrides)>, DocumentError> {
        if !captures_instance_field(field) {
            return Ok(None);
        }
        let Some(start_node) = self.doc.get(id) else {
            return Ok(None);
        };
        let source = match start_node.source_id {
            Some(source) => source,
            None if start_node.kind == NodeKind::Instance => match start_node.component_id {
                Some(component) => component,
                None => return Ok(None),
            },
            None => return Ok(None),
        };
        let mut current = id;
        let mut instance_id = if start_node.kind == NodeKind::Instance {
            Some(id)
        } else {
            None
        };
        let mut steps = 0usize;
        let limit = self.doc.node_count();
        while instance_id.is_none() {
            let Some(node) = self.doc.get(current) else {
                break;
            };
            let Some(parent) = node.parent else {
                break;
            };
            if steps >= limit {
                break;
            }
            steps += 1;
            current = parent;
            if self
                .doc
                .get(current)
                .is_some_and(|node| node.kind == NodeKind::Instance)
            {
                instance_id = Some(current);
            }
        }
        let Some(instance_id) = instance_id else {
            return Ok(None);
        };
        let Some(instance) = self.doc.get(instance_id) else {
            return Ok(None);
        };
        let before = instance.instance_overrides.clone();
        let mut after = before.clone();
        let entry = after.entry(source).or_default();
        if !entry.capture_field(field) || after == before {
            return Ok(None);
        }
        Ok(Some((instance_id, before, after)))
    }

    pub(crate) fn node(&self, id: NodeId) -> Result<&Node, DocumentError> {
        self.doc.get(id).ok_or(DocumentError::NodeNotFound(id))
    }

    /// Creates a page canvas at document root.
    pub fn create_page(&mut self, name: impl Into<SmolStr>) -> Result<NodeId, DocumentError> {
        self.create_raw(None, NodeKind::Canvas, name.into())
    }

    /// Creates a node under `parent`, or a page root when `parent` is `None`.
    pub fn create_node(
        &mut self,
        parent: Option<NodeId>,
        kind: NodeKind,
        name: impl Into<SmolStr>,
    ) -> Result<NodeId, DocumentError> {
        self.create_raw(parent, kind, name.into())
    }

    fn create_raw(
        &mut self,
        parent: Option<NodeId>,
        kind: NodeKind,
        name: SmolStr,
    ) -> Result<NodeId, DocumentError> {
        match parent {
            None => {
                if !kind.is_page() {
                    return Err(DocumentError::InvalidRootKind(kind));
                }
                let mut node = Node::new(NodeId::new(0, 0), kind, name);
                node.parent = None;
                let id = self.doc.arena.insert(node);
                let snapshot = self
                    .doc
                    .arena
                    .get(id)
                    .ok_or(DocumentError::NodeNotFound(id))?
                    .clone();
                let index = Document::u32_from_usize(self.doc.pages.len())?;
                self.doc.pages.push(id);
                self.changes.push(Change::Created {
                    node: Box::new(snapshot),
                    parent: None,
                    index,
                });
                Ok(id)
            }
            Some(parent_id) => {
                if kind.is_page() {
                    return Err(DocumentError::CannotNestPage);
                }
                let parent_node = self
                    .doc
                    .arena
                    .get(parent_id)
                    .ok_or(DocumentError::NodeNotFound(parent_id))?;
                if !parent_node.kind.can_have_children() {
                    return Err(DocumentError::NotAContainer {
                        node: parent_id,
                        kind: parent_node.kind,
                    });
                }
                let mut node = Node::new(NodeId::new(0, 0), kind, name);
                node.parent = Some(parent_id);
                let id = self.doc.arena.insert(node);
                let snapshot = self
                    .doc
                    .arena
                    .get(id)
                    .ok_or(DocumentError::NodeNotFound(id))?
                    .clone();
                let index = {
                    let parent_node = self.doc.node_mut(parent_id)?;
                    let index = parent_node.children.len();
                    parent_node.children.push(id);
                    Document::u32_from_usize(index)?
                };
                self.changes.push(Change::Created {
                    node: Box::new(snapshot),
                    parent: Some(parent_id),
                    index,
                });
                self.mark_component_ancestors_dirty(parent_id);
                Ok(id)
            }
        }
    }

    /// Deletes a node and its whole subtree.
    pub fn delete_subtree(&mut self, id: NodeId) -> Result<usize, DocumentError> {
        let node = self.node(id)?;
        let Some(parent_id) = node.parent else {
            return Err(DocumentError::CannotDeletePageWithSubtree(id));
        };
        let parent_node = self
            .doc
            .arena
            .get(parent_id)
            .ok_or(DocumentError::NodeNotFound(parent_id))?;
        let index = parent_node
            .children
            .iter()
            .position(|child| *child == id)
            .ok_or(DocumentError::ChangeMismatch {
                node: id,
                reason: "node is not present in its parent's child list".to_owned(),
            })?;
        let ids = self.doc.subtree_ids(id);
        let removed = {
            let parent_node = self.doc.node_mut(parent_id)?;
            parent_node.children.remove(index);
            let mut removed = Vec::with_capacity(ids.len());
            for node_id in ids {
                removed.push(self.doc.arena.remove(node_id)?);
            }
            removed
        };
        let count = removed.len();
        self.changes.push(Change::DeletedSubtree {
            root: id,
            parent: Some(parent_id),
            index: Document::u32_from_usize(index)?,
            nodes: removed,
        });
        self.mark_component_ancestors_dirty(parent_id);
        Ok(count)
    }

    /// Deletes a page root and its subtree.
    pub fn delete_page(&mut self, page: NodeId) -> Result<usize, DocumentError> {
        let index = self
            .doc
            .pages
            .iter()
            .position(|candidate| *candidate == page)
            .ok_or(DocumentError::NotAPageRoot(page))?;
        if self.doc.pages.len() <= 1 {
            return Err(DocumentError::CannotDeleteLastPage);
        }
        let ids = self.doc.subtree_ids(page);
        self.doc.pages.remove(index);
        let mut removed = Vec::with_capacity(ids.len());
        for node_id in ids {
            removed.push(self.doc.arena.remove(node_id)?);
        }
        let count = removed.len();
        self.changes.push(Change::DeletedSubtree {
            root: page,
            parent: None,
            index: Document::u32_from_usize(index)?,
            nodes: removed,
        });
        Ok(count)
    }

    /// Recursively clones a subtree, assigning fresh node identifiers.
    pub fn clone_subtree(
        &mut self,
        source: NodeId,
        parent: Option<NodeId>,
        index: Option<u32>,
    ) -> Result<NodeId, DocumentError> {
        let source_kind = self.node(source)?.kind;
        let root_id = match parent {
            None => {
                if !source_kind.is_page() {
                    return Err(DocumentError::InvalidRootKind(source_kind));
                }
                let target_index = match index {
                    Some(value) => Document::index_from_u32(value, None)?,
                    None => self.doc.pages.len(),
                };
                if target_index > self.doc.pages.len() {
                    return Err(DocumentError::InvalidChildIndex {
                        parent: source,
                        index: target_index,
                        len: self.doc.pages.len(),
                    });
                }
                let mut node = self.node(source)?.clone();
                node.parent = None;
                node.children.clear();
                let id = self.doc.arena.insert(node);
                let snapshot = self
                    .doc
                    .arena
                    .get(id)
                    .ok_or(DocumentError::NodeNotFound(id))?
                    .clone();
                self.doc.pages.insert(target_index, id);
                let index_u32 = Document::u32_from_usize(target_index)?;
                self.changes.push(Change::Created {
                    node: Box::new(snapshot),
                    parent: None,
                    index: index_u32,
                });
                id
            }
            Some(parent_id) => {
                if source_kind.is_page() {
                    return Err(DocumentError::CannotNestPage);
                }
                let target_index = {
                    let parent_node = self
                        .doc
                        .arena
                        .get(parent_id)
                        .ok_or(DocumentError::NodeNotFound(parent_id))?;
                    if !parent_node.kind.can_have_children() {
                        return Err(DocumentError::NotAContainer {
                            node: parent_id,
                            kind: parent_node.kind,
                        });
                    }
                    let target_index = match index {
                        Some(value) => Document::index_from_u32(value, Some(parent_id))?,
                        None => parent_node.children.len(),
                    };
                    if target_index > parent_node.children.len() {
                        return Err(DocumentError::InvalidChildIndex {
                            parent: parent_id,
                            index: target_index,
                            len: parent_node.children.len(),
                        });
                    }
                    target_index
                };
                let mut node = self.node(source)?.clone();
                node.parent = Some(parent_id);
                node.children.clear();
                let id = self.doc.arena.insert(node);
                let snapshot = self
                    .doc
                    .arena
                    .get(id)
                    .ok_or(DocumentError::NodeNotFound(id))?
                    .clone();
                let parent_node = self.doc.node_mut(parent_id)?;
                parent_node.children.insert(target_index, id);
                let index_u32 = Document::u32_from_usize(target_index)?;
                self.changes.push(Change::Created {
                    node: Box::new(snapshot),
                    parent: Some(parent_id),
                    index: index_u32,
                });
                self.mark_component_ancestors_dirty(parent_id);
                id
            }
        };
        let mut pending = vec![(source, root_id)];
        while let Some((source_parent, new_parent)) = pending.pop() {
            let child_count = self
                .doc
                .get(source_parent)
                .ok_or(DocumentError::NodeNotFound(source_parent))?
                .children
                .len();
            for child_index in 0..child_count {
                let child_source = self
                    .doc
                    .get(source_parent)
                    .ok_or(DocumentError::NodeNotFound(source_parent))?
                    .children[child_index];
                let mut node = self.node(child_source)?.clone();
                node.parent = Some(new_parent);
                node.children.clear();
                let new_child = self.doc.arena.insert(node);
                let snapshot = self
                    .doc
                    .arena
                    .get(new_child)
                    .ok_or(DocumentError::NodeNotFound(new_child))?
                    .clone();
                let index = {
                    let parent_node = self.doc.node_mut(new_parent)?;
                    let index = parent_node.children.len();
                    parent_node.children.push(new_child);
                    index
                };
                let index_u32 = Document::u32_from_usize(index)?;
                self.changes.push(Change::Created {
                    node: Box::new(snapshot),
                    parent: Some(new_parent),
                    index: index_u32,
                });
                pending.push((child_source, new_child));
            }
        }
        Ok(root_id)
    }

    /// Moves a page root to a new final index in the page list.
    pub fn move_page(&mut self, page: NodeId, index: usize) -> Result<(), DocumentError> {
        let old_index = self
            .doc
            .pages
            .iter()
            .position(|candidate| *candidate == page)
            .ok_or(DocumentError::NotAPageRoot(page))?;
        let len = self.doc.pages.len();
        if index >= len {
            return Err(DocumentError::InvalidChildIndex {
                parent: page,
                index,
                len,
            });
        }
        if old_index == index {
            return Ok(());
        }
        self.doc.pages.remove(old_index);
        self.doc.pages.insert(index, page);
        self.changes.push(Change::PageReordered {
            page,
            before_index: Document::u32_from_usize(old_index)?,
            after_index: Document::u32_from_usize(index)?,
        });
        Ok(())
    }

    /// Moves a node to a new parent and final child index.
    pub fn reparent(
        &mut self,
        id: NodeId,
        new_parent: NodeId,
        index: usize,
    ) -> Result<(), DocumentError> {
        let node = self.node(id)?;
        let Some(old_parent) = node.parent else {
            return Err(DocumentError::CannotReparentPage(id));
        };
        if new_parent == id {
            return Err(DocumentError::CycleDetected {
                node: id,
                new_parent,
            });
        }
        let new_parent_node = self
            .doc
            .arena
            .get(new_parent)
            .ok_or(DocumentError::NodeNotFound(new_parent))?;
        if !new_parent_node.kind.can_have_children() {
            return Err(DocumentError::NotAContainer {
                node: new_parent,
                kind: new_parent_node.kind,
            });
        }
        if self.doc.is_ancestor(id, new_parent) {
            return Err(DocumentError::CycleDetected {
                node: id,
                new_parent,
            });
        }
        let old_parent_node = self
            .doc
            .arena
            .get(old_parent)
            .ok_or(DocumentError::NodeNotFound(old_parent))?;
        let old_index = old_parent_node
            .children
            .iter()
            .position(|child| *child == id)
            .ok_or(DocumentError::ChangeMismatch {
                node: id,
                reason: "node is not present in its parent's child list".to_owned(),
            })?;
        let target_len = if old_parent == new_parent {
            new_parent_node.children.len().saturating_sub(1)
        } else {
            new_parent_node.children.len()
        };
        if index > target_len {
            return Err(DocumentError::InvalidChildIndex {
                parent: new_parent,
                index,
                len: target_len,
            });
        }
        if old_parent == new_parent && old_index == index {
            return Ok(());
        }
        self.mark_component_ancestors_dirty(id);
        {
            let old_parent_node = self.doc.node_mut(old_parent)?;
            old_parent_node.children.remove(old_index);
            let new_parent_node = self.doc.node_mut(new_parent)?;
            new_parent_node.children.insert(index, id);
            let node = self.doc.node_mut(id)?;
            node.parent = Some(new_parent);
        }
        self.changes.push(Change::Reparented {
            node: id,
            before_parent: old_parent,
            before_index: Document::u32_from_usize(old_index)?,
            after_parent: new_parent,
            after_index: Document::u32_from_usize(index)?,
        });
        self.mark_component_ancestors_dirty(id);
        Ok(())
    }

    /// Moves a node to another index within its current parent.
    pub fn reorder(&mut self, id: NodeId, index: usize) -> Result<(), DocumentError> {
        let parent = self
            .node(id)?
            .parent
            .ok_or(DocumentError::CannotReparentPage(id))?;
        self.reparent(id, parent, index)
    }

    /// Moves a node to the end of its parent's child list.
    pub fn bring_to_front(&mut self, id: NodeId) -> Result<(), DocumentError> {
        let parent = self
            .node(id)?
            .parent
            .ok_or(DocumentError::CannotReparentPage(id))?;
        let len = self
            .doc
            .get(parent)
            .ok_or(DocumentError::NodeNotFound(parent))?
            .children
            .len();
        if len == 0 {
            return Ok(());
        }
        self.reparent(id, parent, len - 1)
    }

    /// Moves a node to the start of its parent's child list.
    pub fn send_to_back(&mut self, id: NodeId) -> Result<(), DocumentError> {
        let parent = self
            .node(id)?
            .parent
            .ok_or(DocumentError::CannotReparentPage(id))?;
        self.reparent(id, parent, 0)
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.rollback_recorded();
        }
    }
}
