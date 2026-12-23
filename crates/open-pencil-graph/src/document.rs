//! The document graph: arena storage, pages, queries, validation, and snapshots.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use smol_str::SmolStr;

use crate::{
    DocumentError, DocumentKind, ModeId, Node, NodeId, NodeKind, Transform, Variable,
    VariableCollection, VariableCollectionId, VariableId, arena::NodeArena, arena::Slot,
};

/// Current schema version of [`DocumentSnapshot`].
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

/// One serialized arena slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlotSnapshot {
    /// Generation of the slot.
    pub generation: u32,
    /// Live node, or `None` when the slot is free.
    pub node: Option<Node>,
}

/// A complete serializable snapshot of a document.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DocumentSnapshot {
    /// Schema version of this snapshot.
    pub schema_version: u32,
    /// Document kind.
    pub kind: DocumentKind,
    /// Document display name.
    pub name: SmolStr,
    /// Ordered page root identifiers.
    pub pages: Vec<NodeId>,
    /// Arena slots preserving node identifiers and generations.
    pub slots: Vec<SlotSnapshot>,
    /// Encoded image assets referenced by image paints, keyed by content identifier.
    #[serde(default)]
    pub images: BTreeMap<SmolStr, Arc<[u8]>>,
    /// Revision counter at the time of the snapshot.
    pub revision: u64,
    /// Variable collections keyed by identifier.
    #[serde(default)]
    pub variable_collections: BTreeMap<VariableCollectionId, VariableCollection>,
    /// Variables keyed by identifier.
    #[serde(default)]
    pub variables: BTreeMap<VariableId, Variable>,
    /// Document-level active variable modes.
    #[serde(default)]
    pub active_modes: BTreeMap<VariableCollectionId, ModeId>,
    /// Next generated variable identifier counter.
    #[serde(default)]
    pub next_variable_id: u64,
    /// Next generated collection identifier counter.
    #[serde(default)]
    pub next_collection_id: u64,
    /// Next generated mode identifier counter.
    #[serde(default)]
    pub next_mode_id: u64,
}

/// The document graph: pages, live nodes, and change application.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub(crate) kind: DocumentKind,
    pub(crate) name: SmolStr,
    pub(crate) pages: Vec<NodeId>,
    pub(crate) arena: NodeArena,
    pub(crate) images: BTreeMap<SmolStr, Arc<[u8]>>,
    pub(crate) revision: u64,
    pub(crate) variable_collections: BTreeMap<VariableCollectionId, VariableCollection>,
    pub(crate) variables: BTreeMap<VariableId, Variable>,
    pub(crate) active_modes: BTreeMap<VariableCollectionId, ModeId>,
    pub(crate) next_variable_id: u64,
    pub(crate) next_collection_id: u64,
    pub(crate) next_mode_id: u64,
}

#[derive(Serialize)]
struct SlotSnapshotRef<'a> {
    generation: u32,
    node: Option<&'a Node>,
}

struct SnapshotSlots<'a> {
    slots: &'a [Slot],
}

impl Serialize for SnapshotSlots<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(self.slots.len()))?;
        for slot in self.slots {
            sequence.serialize_element(&SlotSnapshotRef {
                generation: slot.generation,
                node: slot.node.as_ref(),
            })?;
        }
        sequence.end()
    }
}

#[derive(Serialize)]
struct SnapshotRef<'a> {
    schema_version: u32,
    kind: DocumentKind,
    name: &'a SmolStr,
    pages: &'a [NodeId],
    slots: SnapshotSlots<'a>,
    images: &'a BTreeMap<SmolStr, Arc<[u8]>>,
    revision: u64,
    variable_collections: &'a BTreeMap<VariableCollectionId, VariableCollection>,
    variables: &'a BTreeMap<VariableId, Variable>,
    active_modes: &'a BTreeMap<VariableCollectionId, ModeId>,
    next_variable_id: u64,
    next_collection_id: u64,
    next_mode_id: u64,
}

impl Serialize for Document {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        SnapshotRef {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            kind: self.kind,
            name: &self.name,
            pages: &self.pages,
            slots: SnapshotSlots {
                slots: &self.arena.slots,
            },
            images: &self.images,
            revision: self.revision,
            variable_collections: &self.variable_collections,
            variables: &self.variables,
            active_modes: &self.active_modes,
            next_variable_id: self.next_variable_id,
            next_collection_id: self.next_collection_id,
            next_mode_id: self.next_mode_id,
        }
        .serialize(serializer)
    }
}

/// Iterator over a subtree in pre-order (includes the root).
pub struct PreorderIter<'a> {
    doc: &'a Document,
    stack: Vec<NodeId>,
}

impl Iterator for PreorderIter<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        let id = self.stack.pop()?;
        if let Some(node) = self.doc.arena.get(id) {
            for child in node.children.iter().rev() {
                self.stack.push(*child);
            }
        }
        Some(id)
    }
}

impl Document {
    /// Creates a new document with one empty page named `Page 1`.
    #[must_use]
    pub fn new(kind: DocumentKind) -> Self {
        Self::new_named(kind, "Untitled")
    }

    /// Creates a new document with the given display name and one empty page.
    #[must_use]
    pub fn new_named(kind: DocumentKind, name: impl Into<SmolStr>) -> Self {
        let mut arena = NodeArena::new();
        let page_node = Node::new(NodeId::new(0, 0), NodeKind::Canvas, "Page 1");
        let page_id = arena.insert(page_node);
        Self {
            kind,
            name: name.into(),
            pages: vec![page_id],
            arena,
            images: BTreeMap::new(),
            revision: 0,
            variable_collections: BTreeMap::new(),
            variables: BTreeMap::new(),
            active_modes: BTreeMap::new(),
            next_variable_id: 1,
            next_collection_id: 1,
            next_mode_id: 1,
        }
    }

    /// Returns the document kind.
    #[must_use]
    pub const fn kind(&self) -> DocumentKind {
        self.kind
    }

    /// Returns the document display name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Sets the document display name, bumping the revision when it changes.
    pub fn set_name(&mut self, name: impl Into<SmolStr>) {
        let name = name.into();
        if self.name != name {
            self.name = name;
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// Returns the monotonic revision counter.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the ordered page roots.
    #[must_use]
    pub fn pages(&self) -> &[NodeId] {
        &self.pages
    }

    /// Returns the first page when one exists.
    #[must_use]
    pub fn default_page(&self) -> Option<NodeId> {
        self.pages.first().copied()
    }

    /// Returns whether an identifier is a page root.
    #[must_use]
    pub fn is_page(&self, id: NodeId) -> bool {
        self.pages.contains(&id)
    }

    /// Returns the page containing a node, if the node is live.
    #[must_use]
    pub fn page_of(&self, id: NodeId) -> Option<NodeId> {
        let mut current = id;
        loop {
            let node = self.arena.get(current)?;
            match node.parent {
                Some(parent) => current = parent,
                None => {
                    return if node.kind.is_page() && self.pages.contains(&current) {
                        Some(current)
                    } else {
                        None
                    };
                }
            }
        }
    }

    /// Number of live nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.arena.live_count()
    }

    /// Whether a node is live.
    #[must_use]
    pub fn contains(&self, id: NodeId) -> bool {
        self.arena.contains(id)
    }

    /// Returns a live node.
    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.arena.get(id)
    }

    pub(crate) fn node_mut(&mut self, id: NodeId) -> Result<&mut Node, DocumentError> {
        self.arena
            .get_mut(id)
            .ok_or(DocumentError::NodeNotFound(id))
    }

    /// Iterates over all live nodes in arena slot order.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.arena.iter()
    }

    /// Returns the ordered child list of a node.
    #[must_use]
    pub fn children(&self, id: NodeId) -> Option<&[NodeId]> {
        self.get(id).map(|node| node.children.as_slice())
    }

    /// Returns the parent of a node, or `None` for a page root or missing node.
    #[must_use]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.get(id).and_then(|node| node.parent)
    }

    /// Returns the ancestor chain from nearest parent up to the page root.
    #[must_use]
    pub fn ancestors(&self, id: NodeId) -> Vec<NodeId> {
        let mut result = Vec::new();
        let Some(mut current) = self.parent(id) else {
            return result;
        };
        let limit = self.arena.slots.len();
        let mut steps = 0;
        while steps < limit {
            result.push(current);
            match self.parent(current) {
                Some(parent) => current = parent,
                None => break,
            }
            steps += 1;
        }
        result
    }

    /// Returns whether `ancestor` is a strict ancestor of `node`.
    #[must_use]
    pub fn is_ancestor(&self, ancestor: NodeId, node: NodeId) -> bool {
        let mut current = self.parent(node);
        let limit = self.arena.slots.len();
        let mut steps = 0;
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            if steps >= limit {
                break;
            }
            steps += 1;
            current = self.parent(id);
        }
        false
    }

    /// Iterates over a subtree in pre-order, including the root.
    #[must_use]
    pub fn subtree_preorder(&self, root: NodeId) -> PreorderIter<'_> {
        let stack = if self.contains(root) {
            vec![root]
        } else {
            Vec::new()
        };
        PreorderIter { doc: self, stack }
    }

    /// Collects a subtree in pre-order, including the root.
    #[must_use]
    pub fn subtree_ids(&self, root: NodeId) -> Vec<NodeId> {
        self.subtree_preorder(root).collect()
    }

    /// Returns the accumulated translation and rotation of a node relative to the document.
    ///
    /// This is a first-stage approximation that sums ancestor offsets; full matrix composition
    /// arrives with the geometry stage.
    #[must_use]
    pub fn absolute_transform(&self, id: NodeId) -> Option<Transform> {
        let node = self.get(id)?;
        let mut transform = node.transform;
        let mut parent = node.parent;
        let mut steps = 0;
        let limit = self.arena.slots.len();
        while let Some(parent_id) = parent {
            if steps >= limit {
                return None;
            }
            let parent_node = self.get(parent_id)?;
            transform.x += parent_node.transform.x;
            transform.y += parent_node.transform.y;
            transform.rotation += parent_node.transform.rotation;
            parent = parent_node.parent;
            steps += 1;
        }
        Some(transform)
    }

    /// Validates structural and value invariants of the document.
    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.pages.is_empty() {
            return Err(DocumentError::Invariant {
                reason: "document has no pages".to_owned(),
            });
        }
        let slot_count = self.arena.slots.len();
        let mut visited = vec![false; slot_count];
        for page in &self.pages {
            let Some(node) = self.arena.get(*page) else {
                return Err(DocumentError::Invariant {
                    reason: format!("page {page} does not point at a live node"),
                });
            };
            if !node.kind.is_page() {
                return Err(DocumentError::Invariant {
                    reason: format!("page {page} has kind {:?} instead of Canvas", node.kind),
                });
            }
            if node.parent.is_some() {
                return Err(DocumentError::Invariant {
                    reason: format!("page {page} has a parent"),
                });
            }
            let mut stack = vec![(*page, None::<NodeId>)];
            while let Some((id, expected_parent)) = stack.pop() {
                let node = self.arena.get(id).ok_or_else(|| DocumentError::Invariant {
                    reason: format!("child {id} does not exist"),
                })?;
                let index = usize::try_from(id.index).map_err(|_| DocumentError::Invariant {
                    reason: format!("node index {} is out of range", id.index),
                })?;
                let Some(flag) = visited.get_mut(index) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {id} index is outside the arena"),
                    });
                };
                if *flag {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "node {id} is reachable more than once (cycle or duplicate)"
                        ),
                    });
                }
                *flag = true;
                if node.parent != expected_parent {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {id} parent does not match its parent's child list"),
                    });
                }
                if !node.is_valid() {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {id} has invalid field values"),
                    });
                }
                if node.kind.is_page() && (id != *page || expected_parent.is_some()) {
                    return Err(DocumentError::Invariant {
                        reason: format!("nested page canvas {id}"),
                    });
                }
                if !node.children.is_empty() && !node.kind.can_have_children() {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {id} of kind {:?} has children", node.kind),
                    });
                }
                for child in node.children.iter().rev() {
                    if self.arena.get(*child).is_none() {
                        return Err(DocumentError::Invariant {
                            reason: format!("node {id} references missing child {child}"),
                        });
                    }
                    stack.push((*child, Some(id)));
                }
            }
        }
        for (index, slot) in self.arena.slots.iter().enumerate() {
            if let Some(node) = &slot.node {
                let expected_index =
                    u32::try_from(index).map_err(|_| DocumentError::Invariant {
                        reason: "arena has too many slots".to_owned(),
                    })?;
                if node.id.index != expected_index || node.id.generation != slot.generation {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {} does not match its arena slot", node.id),
                    });
                }
                if !visited.get(index).copied().unwrap_or(false) {
                    return Err(DocumentError::Invariant {
                        reason: format!("orphan or cyclic node {}", node.id),
                    });
                }
            }
        }
        self.validate_variables()?;
        self.validate_instances()?;
        Ok(())
    }

    /// Returns an encoded image asset referenced by an image paint.
    #[must_use]
    pub fn image(&self, key: &str) -> Option<&[u8]> {
        self.images.get(key).map(AsRef::as_ref)
    }

    /// Iterates over all embedded image assets.
    pub fn images(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.images
            .iter()
            .map(|(key, bytes)| (key.as_str(), bytes.as_ref()))
    }

    /// Inserts an encoded image asset, returning whether it replaced an existing entry.
    pub fn insert_image(&mut self, key: impl Into<SmolStr>, bytes: impl Into<Arc<[u8]>>) -> bool {
        self.images.insert(key.into(), bytes.into()).is_some()
    }

    /// Removes an encoded image asset.
    pub fn remove_image(&mut self, key: &str) -> Option<Arc<[u8]>> {
        self.images.remove(key)
    }

    /// Captures a serializable snapshot preserving identifiers and arena generations.
    #[must_use]
    pub fn snapshot(&self) -> DocumentSnapshot {
        let slots = self
            .arena
            .slots
            .iter()
            .map(|slot| SlotSnapshot {
                generation: slot.generation,
                node: slot.node.clone(),
            })
            .collect();
        DocumentSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            kind: self.kind,
            name: self.name.clone(),
            pages: self.pages.clone(),
            slots,
            images: self.images.clone(),
            revision: self.revision,
            variable_collections: self.variable_collections.clone(),
            variables: self.variables.clone(),
            active_modes: self.active_modes.clone(),
            next_variable_id: self.next_variable_id,
            next_collection_id: self.next_collection_id,
            next_mode_id: self.next_mode_id,
        }
    }

    /// Rebuilds a validated document from a snapshot.
    pub fn from_snapshot(snapshot: DocumentSnapshot) -> Result<Self, DocumentError> {
        if snapshot.schema_version != SNAPSHOT_SCHEMA_VERSION {
            return Err(DocumentError::InvalidSnapshot {
                reason: format!(
                    "unsupported schema version {} (expected {})",
                    snapshot.schema_version, SNAPSHOT_SCHEMA_VERSION
                ),
            });
        }
        let mut slots = Vec::with_capacity(snapshot.slots.len());
        for (index, slot) in snapshot.slots.into_iter().enumerate() {
            if let Some(node) = &slot.node {
                let expected_index =
                    u32::try_from(index).map_err(|_| DocumentError::InvalidSnapshot {
                        reason: "arena has too many slots".to_owned(),
                    })?;
                if node.id.index != expected_index || node.id.generation != slot.generation {
                    return Err(DocumentError::InvalidSnapshot {
                        reason: format!(
                            "node {} does not match slot index {} generation {}",
                            node.id, expected_index, slot.generation
                        ),
                    });
                }
                if !node.is_valid() {
                    return Err(DocumentError::InvalidSnapshot {
                        reason: format!("node {} has invalid field values", node.id),
                    });
                }
            }
            slots.push(Slot {
                generation: slot.generation,
                node: slot.node,
            });
        }
        let arena = NodeArena::from_slots(slots)?;
        let mut document = Self {
            kind: snapshot.kind,
            name: snapshot.name,
            pages: snapshot.pages,
            arena,
            images: snapshot.images,
            revision: snapshot.revision,
            variable_collections: snapshot.variable_collections,
            variables: snapshot.variables,
            active_modes: snapshot.active_modes,
            next_variable_id: snapshot.next_variable_id,
            next_collection_id: snapshot.next_collection_id,
            next_mode_id: snapshot.next_mode_id,
        };
        document.normalize_variable_counters();
        document.validate()?;
        Ok(document)
    }

    /// Serializes a snapshot to JSON.
    pub fn to_json(&self) -> Result<String, DocumentError> {
        serde_json::to_string(self).map_err(|error| DocumentError::Serialization {
            format: "json",
            message: error.to_string(),
        })
    }

    /// Deserializes a validated document from JSON.
    pub fn from_json(text: &str) -> Result<Self, DocumentError> {
        let snapshot: DocumentSnapshot =
            serde_json::from_str(text).map_err(|error| DocumentError::Serialization {
                format: "json",
                message: error.to_string(),
            })?;
        Self::from_snapshot(snapshot)
    }

    /// Serializes a snapshot to postcard bytes.
    pub fn to_postcard(&self) -> Result<Vec<u8>, DocumentError> {
        postcard::to_allocvec(self).map_err(|error| DocumentError::Serialization {
            format: "postcard",
            message: error.to_string(),
        })
    }

    /// Deserializes a validated document from postcard bytes.
    pub fn from_postcard(bytes: &[u8]) -> Result<Self, DocumentError> {
        let snapshot: DocumentSnapshot =
            postcard::from_bytes(bytes).map_err(|error| DocumentError::Serialization {
                format: "postcard",
                message: error.to_string(),
            })?;
        Self::from_snapshot(snapshot)
    }

    /// Begins a transaction over this document.
    pub fn transaction(&mut self) -> crate::Transaction<'_> {
        crate::Transaction::new(self)
    }
}
