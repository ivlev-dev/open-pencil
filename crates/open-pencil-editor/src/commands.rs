//! High-level editor commands that mutate the document and record history.

use std::collections::HashMap;

use open_pencil_graph::{Document, DocumentError, NodeId, NodeKind, Rect, TextPayload, Transform};
use smol_str::SmolStr;

use crate::{Editor, EditorError};

impl Editor {
    /// Default offset applied to duplicated nodes.
    pub const DUPLICATE_OFFSET: f32 = 10.0;

    /// Creates a node of the given kind on the current page and selects it.
    pub fn create_node(&mut self, kind: NodeKind) -> Result<NodeId, EditorError> {
        let page = self.current_page()?;
        self.create_node_in(page, kind, kind.default_name())
    }

    /// Creates a node of the given kind inside `parent` and selects it.
    pub fn create_node_in(
        &mut self,
        parent: NodeId,
        kind: NodeKind,
        name: impl Into<SmolStr>,
    ) -> Result<NodeId, EditorError> {
        let name = name.into();
        self.with_tx("Create node", None, |tx| {
            let id = tx.create_node(Some(parent), kind, name)?;
            if kind.supports_text() {
                tx.set_text(id, TextPayload::default())?;
            }
            Ok((id, Some(vec![id])))
        })
    }

    /// Deletes every top-level selected node and its subtree.
    pub fn delete_selection(&mut self) -> Result<usize, EditorError> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Ok(0);
        }
        self.with_tx("Delete selection", None, |tx| {
            let mut deleted = 0usize;
            for id in &ids {
                if tx.document().contains(*id) {
                    deleted += tx.delete_subtree(*id)?;
                }
            }
            Ok((deleted, Some(Vec::new())))
        })
    }

    /// Duplicates the selection with the default offset and selects the copies.
    pub fn duplicate_selection(&mut self) -> Result<Vec<NodeId>, EditorError> {
        self.duplicate_selection_with_offset(Self::DUPLICATE_OFFSET)
    }

    /// Duplicates the selection, offsetting the copied roots by `offset` on both axes.
    pub fn duplicate_selection_with_offset(
        &mut self,
        offset: f32,
    ) -> Result<Vec<NodeId>, EditorError> {
        if !offset.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "offset",
                reason: "duplicate offset must be finite".to_owned(),
            });
        }
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_tx("Duplicate", None, |tx| {
            let mut copies = Vec::new();
            for id in &ids {
                if !tx.document().contains(*id) {
                    continue;
                }
                let Some(parent) = tx.document().parent(*id) else {
                    continue;
                };
                let copy = tx.clone_subtree(*id, Some(parent), None)?;
                if offset != 0.0 {
                    tx.move_by(copy, offset, offset)?;
                }
                copies.push(copy);
            }
            Ok((copies.clone(), Some(copies)))
        })
    }

    /// Renames one node.
    pub fn rename_node(&mut self, id: NodeId, name: impl Into<SmolStr>) -> Result<(), EditorError> {
        let name = name.into();
        self.with_tx("Rename", None, |tx| {
            tx.rename(id, name)?;
            Ok(((), None))
        })
    }

    /// Renames the primary selected node.
    pub fn rename_selected(&mut self, name: impl Into<SmolStr>) -> Result<(), EditorError> {
        let id = self
            .primary_selection()
            .ok_or(EditorError::EmptySelection)?;
        self.rename_node(id, name)
    }

    /// Moves one node by a delta.
    pub fn move_node_by(&mut self, id: NodeId, dx: f32, dy: f32) -> Result<(), EditorError> {
        self.with_tx("Move", None, |tx| {
            tx.move_by(id, dx, dy)?;
            Ok(((), None))
        })
    }

    /// Moves one node to an absolute position relative to its parent.
    pub fn move_node_to(&mut self, id: NodeId, x: f32, y: f32) -> Result<(), EditorError> {
        self.with_tx("Move", None, |tx| {
            tx.move_to(id, x, y)?;
            Ok(((), None))
        })
    }

    /// Moves every top-level selected node by a delta.
    pub fn move_selection_by(&mut self, dx: f32, dy: f32) -> Result<(), EditorError> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "transform",
                reason: "movement delta must be finite".to_owned(),
            });
        }
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Move selection", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.move_by(*id, dx, dy)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Moves the selection so that the first selected node is positioned at `(x, y)`.
    pub fn move_selection_to(&mut self, x: f32, y: f32) -> Result<(), EditorError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "transform",
                reason: "target position must be finite".to_owned(),
            });
        }
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        let Some(first) = ids.first().copied() else {
            return Ok(());
        };
        let Some(node) = self.document().get(first) else {
            return Ok(());
        };
        let dx = x - node.transform.x;
        let dy = y - node.transform.y;
        self.move_selection_by(dx, dy)
    }

    /// Resizes one node.
    pub fn resize_node(&mut self, id: NodeId, width: f32, height: f32) -> Result<(), EditorError> {
        self.with_tx("Resize", None, |tx| {
            tx.resize(id, width, height)?;
            Ok(((), None))
        })
    }

    /// Resizes every top-level selected node to the given dimensions.
    pub fn resize_selection(&mut self, width: f32, height: f32) -> Result<(), EditorError> {
        if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
            return Err(EditorError::InvalidValue {
                field: "transform",
                reason: "size must be finite and non-negative".to_owned(),
            });
        }
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Resize selection", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.resize(*id, width, height)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets visibility of one node.
    pub fn set_node_visible(&mut self, id: NodeId, visible: bool) -> Result<(), EditorError> {
        self.with_tx("Set visibility", None, |tx| {
            tx.set_visible(id, visible)?;
            Ok(((), None))
        })
    }

    /// Sets visibility of every top-level selected node.
    pub fn set_selection_visible(&mut self, visible: bool) -> Result<(), EditorError> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set visibility", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_visible(*id, visible)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets lock state of one node.
    pub fn set_node_locked(&mut self, id: NodeId, locked: bool) -> Result<(), EditorError> {
        self.with_tx("Set lock", None, |tx| {
            tx.set_locked(id, locked)?;
            Ok(((), None))
        })
    }

    /// Sets lock state of every top-level selected node.
    pub fn set_selection_locked(&mut self, locked: bool) -> Result<(), EditorError> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set lock", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_locked(*id, locked)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Reorders one node within its parent.
    pub fn reorder_node(&mut self, id: NodeId, index: usize) -> Result<(), EditorError> {
        self.with_tx("Reorder", None, |tx| {
            tx.reorder(id, index)?;
            Ok(((), None))
        })
    }

    /// Brings one node to the front of its parent.
    pub fn bring_node_to_front(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.with_tx("Bring to front", None, |tx| {
            tx.bring_to_front(id)?;
            Ok(((), None))
        })
    }

    /// Sends one node to the back of its parent.
    pub fn send_node_to_back(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.with_tx("Send to back", None, |tx| {
            tx.send_to_back(id)?;
            Ok(((), None))
        })
    }

    /// Brings every top-level selected node to the front of its parent, preserving order.
    pub fn bring_selection_to_front(&mut self) -> Result<(), EditorError> {
        let positions = self.selection_positions();
        if positions.is_empty() {
            return Ok(());
        }
        self.with_tx("Bring to front", None, |tx| {
            for (_, _, id) in positions {
                if tx.document().contains(id) {
                    tx.bring_to_front(id)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sends every top-level selected node to the back of its parent, preserving order.
    pub fn send_selection_to_back(&mut self) -> Result<(), EditorError> {
        let mut positions = self.selection_positions();
        if positions.is_empty() {
            return Ok(());
        }
        positions.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        self.with_tx("Send to back", None, |tx| {
            for (_, _, id) in positions {
                if tx.document().contains(id) {
                    tx.send_to_back(id)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Groups the top-level selection into a new group placed at its common ancestor.
    pub fn group_selection(&mut self) -> Result<Option<NodeId>, EditorError> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Ok(None);
        }
        self.with_tx("Group", None, |tx| {
            let (common, items, bounds, parent_origin) = {
                let doc = tx.document();
                let first_parent = doc.parent(ids[0]).ok_or_else(|| {
                    EditorError::InvalidOperation("cannot group page roots".to_owned())
                })?;
                let mut common = first_parent;
                for id in &ids[1..] {
                    while !is_same_or_ancestor(doc, common, *id) {
                        common = doc.parent(common).ok_or_else(|| {
                            EditorError::InvalidOperation(
                                "cannot group nodes from different pages".to_owned(),
                            )
                        })?;
                    }
                }
                let ranks: HashMap<NodeId, usize> = doc
                    .subtree_preorder(common)
                    .enumerate()
                    .map(|(rank, id)| (id, rank))
                    .collect();
                let mut ordered = ids.clone();
                ordered.sort_by_key(|id| ranks.get(id).copied().unwrap_or(usize::MAX));
                let parent_transform = doc
                    .absolute_transform(common)
                    .ok_or(EditorError::Document(DocumentError::NodeNotFound(common)))?;
                let mut items = Vec::with_capacity(ordered.len());
                let mut union: Option<Rect> = None;
                for id in ordered {
                    let transform = doc
                        .absolute_transform(id)
                        .ok_or(EditorError::Document(DocumentError::NodeNotFound(id)))?;
                    let rect = transform.bounds();
                    union = Some(match union {
                        Some(existing) => existing.union(rect),
                        None => rect,
                    });
                    items.push((id, transform.x, transform.y));
                }
                let bounds = union.ok_or_else(|| {
                    EditorError::InvalidOperation("selection has no bounds".to_owned())
                })?;
                (
                    common,
                    items,
                    bounds,
                    (parent_transform.x, parent_transform.y),
                )
            };
            let group_id = tx.create_node(Some(common), NodeKind::Group, "Group")?;
            tx.set_transform(
                group_id,
                Transform::new(
                    bounds.x - parent_origin.0,
                    bounds.y - parent_origin.1,
                    bounds.width,
                    bounds.height,
                ),
            )?;
            for (id, abs_x, abs_y) in &items {
                let next_index = tx.document().children(group_id).map_or(0, <[NodeId]>::len);
                tx.reparent(*id, group_id, next_index)?;
                tx.move_to(*id, *abs_x - bounds.x, *abs_y - bounds.y)?;
            }
            Ok((Some(group_id), Some(vec![group_id])))
        })
    }

    /// Ungroups every selected group, moving its children to its parent.
    pub fn ungroup_selection(&mut self) -> Result<Vec<NodeId>, EditorError> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        let groups: Vec<NodeId> = ids
            .into_iter()
            .filter(|id| {
                self.document()
                    .get(*id)
                    .is_some_and(|node| node.kind == NodeKind::Group)
            })
            .collect();
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        self.with_tx("Ungroup", None, |tx| {
            let mut released = Vec::new();
            for group in &groups {
                if !tx.document().contains(*group) {
                    continue;
                }
                let Some(parent_id) = tx.document().parent(*group) else {
                    continue;
                };
                let Some(group_node) = tx.document().get(*group) else {
                    continue;
                };
                if group_node.kind != NodeKind::Group {
                    continue;
                }
                let group_transform = group_node.transform;
                let group_index = tx
                    .document()
                    .children(parent_id)
                    .and_then(|children| children.iter().position(|child| child == group))
                    .unwrap_or(0);
                let children = tx
                    .document()
                    .children(*group)
                    .map(<[NodeId]>::to_vec)
                    .unwrap_or_default();
                for (offset, child) in children.iter().enumerate() {
                    let Some(child_node) = tx.document().get(*child) else {
                        continue;
                    };
                    let child_transform = child_node.transform;
                    tx.reparent(*child, parent_id, group_index + offset)?;
                    tx.move_to(
                        *child,
                        child_transform.x + group_transform.x,
                        child_transform.y + group_transform.y,
                    )?;
                    released.push(*child);
                }
                tx.delete_subtree(*group)?;
            }
            Ok((released.clone(), Some(released)))
        })
    }

    fn selection_positions(&self) -> Vec<(NodeId, usize, NodeId)> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        let mut positions = Vec::new();
        for id in ids {
            let Some(parent) = self.document().parent(id) else {
                continue;
            };
            let Some(children) = self.document().children(parent) else {
                continue;
            };
            let Some(index) = children.iter().position(|child| *child == id) else {
                continue;
            };
            positions.push((parent, index, id));
        }
        positions.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        positions
    }
}

fn is_same_or_ancestor(doc: &Document, ancestor: NodeId, node: NodeId) -> bool {
    ancestor == node || doc.is_ancestor(ancestor, node)
}
