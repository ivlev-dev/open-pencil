//! Component slots and slot content insertion on instances.

use std::collections::BTreeSet;

use smol_str::SmolStr;

use crate::{ChangeSet, Document, DocumentError, NodeField, NodeId, NodeKind, Transaction};

#[derive(Debug, Clone)]
pub(crate) struct SlotContentSnapshot {
    pub(crate) slot_name: SmolStr,
    pub(crate) roots: Vec<NodeId>,
}

impl Document {
    /// Finds a slot node by name inside an instance subtree.
    #[must_use]
    pub fn find_instance_slot(&self, instance_id: NodeId, slot_name: &str) -> Option<NodeId> {
        let node = self.get(instance_id)?;
        if node.kind != NodeKind::Instance {
            return None;
        }
        self.subtree_preorder(instance_id).skip(1).find(|id| {
            self.get(*id)
                .is_some_and(|candidate| candidate.slot_name.as_deref() == Some(slot_name))
        })
    }

    pub(crate) fn collect_instance_slot_content(
        &self,
        instance_id: NodeId,
    ) -> Vec<SlotContentSnapshot> {
        let mut content = Vec::new();
        for id in self.subtree_preorder(instance_id).skip(1) {
            let Some(node) = self.get(id) else {
                continue;
            };
            let Some(slot_name) = node.slot_name.clone() else {
                continue;
            };
            let roots: Vec<NodeId> = node
                .children
                .iter()
                .copied()
                .filter(|child| {
                    self.get(*child)
                        .is_some_and(|candidate| candidate.source_id.is_none())
                })
                .collect();
            if !roots.is_empty() {
                content.push(SlotContentSnapshot { slot_name, roots });
            }
        }
        content
    }
}

impl Transaction<'_> {
    fn replace_slot_name(
        &mut self,
        id: NodeId,
        slot_name: Option<SmolStr>,
    ) -> Result<(), DocumentError> {
        let node = self.node(id)?.clone();
        if node.kind.is_page() || !node.kind.can_have_children() {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {id} cannot be a slot"),
            });
        }
        if let Some(name) = &slot_name
            && name.trim().is_empty()
        {
            return Err(DocumentError::InvalidValue {
                field: "slot_name",
                reason: "slot name must not be empty".to_owned(),
            });
        }
        if node.slot_name == slot_name {
            return Ok(());
        }
        self.doc.node_mut(id)?.slot_name = slot_name.clone();
        self.record_field(
            id,
            NodeField::SlotName(node.slot_name),
            NodeField::SlotName(slot_name),
        )
    }

    /// Marks a container node as a named slot.
    pub fn set_slot_name(
        &mut self,
        id: NodeId,
        slot_name: impl Into<SmolStr>,
    ) -> Result<(), DocumentError> {
        self.replace_slot_name(id, Some(slot_name.into()))
    }

    /// Clears the slot marker from a node.
    pub fn clear_slot_name(&mut self, id: NodeId) -> Result<(), DocumentError> {
        self.replace_slot_name(id, None)
    }

    fn validate_slot_content(
        &self,
        instance_id: NodeId,
        slot_id: NodeId,
        id: NodeId,
    ) -> Result<(), DocumentError> {
        if !self.doc.contains(id) {
            return Err(DocumentError::NodeNotFound(id));
        }
        if self.doc.is_page(id) {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: "a page cannot be inserted into a slot".to_owned(),
            });
        }
        if id == instance_id
            || id == slot_id
            || self.doc.is_ancestor(id, slot_id)
            || self.doc.is_ancestor(id, instance_id)
        {
            return Err(DocumentError::CycleDetected {
                node: id,
                new_parent: slot_id,
            });
        }
        Ok(())
    }

    fn detach_component_source(&mut self, id: NodeId) -> Result<(), DocumentError> {
        let source = self.node(id)?.source_id;
        if let Some(source) = source {
            self.doc.node_mut(id)?.source_id = None;
            self.record_raw_field(
                id,
                NodeField::SourceId(Some(source)),
                NodeField::SourceId(None),
            )?;
        }
        Ok(())
    }

    /// Replaces the content of a named slot on an instance.
    pub fn set_instance_slot_content(
        &mut self,
        instance_id: NodeId,
        slot_name: impl Into<SmolStr>,
        content_ids: &[NodeId],
    ) -> Result<(), DocumentError> {
        let slot_name = slot_name.into();
        let instance = self.node(instance_id)?.clone();
        if instance.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        let slot_id = self
            .doc
            .find_instance_slot(instance_id, slot_name.as_str())
            .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                reason: format!("instance {instance_id} has no slot named {slot_name}"),
            })?;
        let mut requested = BTreeSet::new();
        for id in content_ids {
            self.validate_slot_content(instance_id, slot_id, *id)?;
            requested.insert(*id);
        }
        let existing: Vec<NodeId> = self
            .node(slot_id)?
            .children
            .iter()
            .copied()
            .filter(|child| {
                self.doc
                    .get(*child)
                    .is_some_and(|candidate| candidate.source_id.is_none())
            })
            .collect();
        for child in existing {
            if !requested.contains(&child) && self.doc.contains(child) {
                self.delete_subtree(child)?;
            }
        }
        for id in content_ids {
            if !self.doc.contains(*id) {
                continue;
            }
            self.detach_component_source(*id)?;
            if self.doc.parent(*id) != Some(slot_id) {
                let index = self.node(slot_id)?.children.len();
                self.reparent(*id, slot_id, index)?;
            }
        }
        Ok(())
    }

    /// Inserts one node as additional content of a named slot on an instance.
    pub fn insert_into_instance_slot(
        &mut self,
        instance_id: NodeId,
        slot_name: impl Into<SmolStr>,
        content_id: NodeId,
    ) -> Result<(), DocumentError> {
        let slot_name = slot_name.into();
        let instance = self.node(instance_id)?.clone();
        if instance.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        let slot_id = self
            .doc
            .find_instance_slot(instance_id, slot_name.as_str())
            .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                reason: format!("instance {instance_id} has no slot named {slot_name}"),
            })?;
        self.validate_slot_content(instance_id, slot_id, content_id)?;
        self.detach_component_source(content_id)?;
        if self.doc.parent(content_id) != Some(slot_id) {
            let index = self.node(slot_id)?.children.len();
            self.reparent(content_id, slot_id, index)?;
        }
        Ok(())
    }
}

impl Document {
    /// Marks a node as a slot and commits the transaction.
    pub fn set_slot_name(
        &mut self,
        id: NodeId,
        slot_name: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_slot_name(id, slot_name)?;
        tx.commit()
    }

    /// Clears a slot marker and commits the transaction.
    pub fn clear_slot_name(&mut self, id: NodeId) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.clear_slot_name(id)?;
        tx.commit()
    }

    /// Replaces slot content on an instance and commits the transaction.
    pub fn set_instance_slot_content(
        &mut self,
        instance: NodeId,
        slot_name: impl Into<SmolStr>,
        content_ids: &[NodeId],
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_instance_slot_content(instance, slot_name, content_ids)?;
        tx.commit()
    }

    /// Inserts slot content on an instance and commits the transaction.
    pub fn insert_into_instance_slot(
        &mut self,
        instance: NodeId,
        slot_name: impl Into<SmolStr>,
        content_id: NodeId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.insert_into_instance_slot(instance, slot_name, content_id)?;
        tx.commit()
    }
}
