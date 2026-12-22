//! Generational arena storing live nodes.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{DocumentError, Node, NodeId};

/// One arena slot with its generation and optional live node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Slot {
    /// Generation of the slot.
    pub(crate) generation: u32,
    /// Live node, or `None` when the slot is free.
    pub(crate) node: Option<Node>,
}

/// A generational arena keyed by [`NodeId`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub(crate) struct NodeArena {
    pub(crate) slots: Vec<Slot>,
    free: BTreeSet<u32>,
}

impl NodeArena {
    /// Creates an empty arena.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Allocates a new slot and node, assigning a fresh generation on reuse.
    pub(crate) fn insert(&mut self, mut node: Node) -> NodeId {
        if let Some(index) = self.free.pop_first()
            && let Some(slot) = self.slots.get_mut(Self::slot_index(index))
        {
            slot.generation = slot.generation.wrapping_add(1);
            let id = NodeId::new(index, slot.generation);
            node.id = id;
            slot.node = Some(node);
            return id;
        }
        self.push_new(node)
    }

    fn push_new(&mut self, mut node: Node) -> NodeId {
        let index = u32::try_from(self.slots.len()).unwrap_or(u32::MAX);
        let generation = 1;
        let id = NodeId::new(index, generation);
        node.id = id;
        self.slots.push(Slot {
            generation,
            node: Some(node),
        });
        id
    }

    fn slot_index(index: u32) -> usize {
        usize::try_from(index).unwrap_or(usize::MAX)
    }

    /// Restores a node at the exact identifier stored in the node.
    pub(crate) fn restore(&mut self, node: Node) -> Result<(), DocumentError> {
        let index = usize::try_from(node.id.index).map_err(|_| DocumentError::InvalidSnapshot {
            reason: format!("node index {} does not fit in memory", node.id.index),
        })?;
        let Some(slot) = self.slots.get_mut(index) else {
            return Err(DocumentError::ChangeMismatch {
                node: node.id,
                reason: "arena slot is missing for restored node".to_owned(),
            });
        };
        if slot.node.is_some() {
            return Err(DocumentError::DuplicateNode(node.id));
        }
        let id = node.id;
        slot.generation = id.generation;
        slot.node = Some(node);
        self.free.remove(&id.index);
        Ok(())
    }

    /// Removes and returns a live node without changing its slot generation.
    pub(crate) fn remove(&mut self, id: NodeId) -> Result<Node, DocumentError> {
        let index = usize::try_from(id.index).map_err(|_| DocumentError::NodeNotFound(id))?;
        let slot = self
            .slots
            .get_mut(index)
            .ok_or(DocumentError::NodeNotFound(id))?;
        if slot.generation != id.generation {
            return Err(DocumentError::NodeNotFound(id));
        }
        let node = slot.node.take().ok_or(DocumentError::NodeNotFound(id))?;
        self.free.insert(id.index);
        Ok(node)
    }

    /// Returns a live node by identifier.
    pub(crate) fn get(&self, id: NodeId) -> Option<&Node> {
        let index = usize::try_from(id.index).ok()?;
        let slot = self.slots.get(index)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_ref()
    }

    /// Returns a mutable live node by identifier.
    pub(crate) fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let index = usize::try_from(id.index).ok()?;
        let slot = self.slots.get_mut(index)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_mut()
    }

    /// Returns whether a live node exists for the identifier.
    pub(crate) fn contains(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    /// Number of live nodes.
    pub(crate) fn live_count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.node.is_some()).count()
    }

    /// Iterates over live nodes in slot order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Node> {
        self.slots.iter().filter_map(|slot| slot.node.as_ref())
    }

    /// Rebuilds an arena from a snapshot of slots, recomputing the free list.
    pub(crate) fn from_slots(slots: Vec<Slot>) -> Result<Self, DocumentError> {
        let mut free = BTreeSet::new();
        for (index, slot) in slots.iter().enumerate() {
            if slot.node.is_none() {
                let index = u32::try_from(index).map_err(|_| DocumentError::InvalidSnapshot {
                    reason: "arena has too many slots".to_owned(),
                })?;
                free.insert(index);
            }
        }
        Ok(Self { slots, free })
    }
}
