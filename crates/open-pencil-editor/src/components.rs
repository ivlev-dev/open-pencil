//! Undoable editor commands for components, instances, component sets, and overrides.

use open_pencil_graph::{NodeId, NodeKind, Point};
use smol_str::SmolStr;

use crate::{Editor, EditorError};

impl Editor {
    /// Converts the single selected node into a component or wraps several selected nodes in one.
    pub fn create_component_from_selection(&mut self) -> Result<NodeId, EditorError> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Err(EditorError::EmptySelection);
        }
        self.with_tx("Create component", None, |tx| {
            let id = tx.create_component_from_ids(&ids)?;
            Ok((id, Some(vec![id])))
        })
    }

    /// Creates a component from the selection and renames it.
    pub fn create_component_from_selection_named(
        &mut self,
        name: impl Into<SmolStr>,
    ) -> Result<NodeId, EditorError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(EditorError::InvalidValue {
                field: "name",
                reason: "component name must not be empty".to_owned(),
            });
        }
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Err(EditorError::EmptySelection);
        }
        self.with_tx("Create component", None, |tx| {
            let id = tx.create_component_from_ids(&ids)?;
            tx.rename(id, name)?;
            Ok((id, Some(vec![id])))
        })
    }

    /// Wraps selected components in a component set.
    pub fn create_component_set_from_selection(&mut self) -> Result<NodeId, EditorError> {
        let selected = self.state().selection.to_vec();
        let ids = self.top_level_ids(&selected);
        if ids.is_empty() {
            return Err(EditorError::EmptySelection);
        }
        self.with_tx("Create component set", None, |tx| {
            let id = tx.create_component_set_from_ids(&ids)?;
            Ok((id, Some(vec![id])))
        })
    }

    /// Creates an instance of a component under `parent` at `position` and selects it.
    pub fn create_instance(
        &mut self,
        component_id: NodeId,
        parent: NodeId,
        position: Point,
    ) -> Result<NodeId, EditorError> {
        self.with_tx("Create instance", None, |tx| {
            let id = tx.create_instance(component_id, parent, position)?;
            Ok((id, Some(vec![id])))
        })
    }

    /// Creates an instance on the current page at `position` and selects it.
    pub fn create_instance_on_current_page(
        &mut self,
        component_id: NodeId,
        position: Point,
    ) -> Result<NodeId, EditorError> {
        let page = self.current_page()?;
        self.create_instance(component_id, page, position)
    }

    /// Detaches an instance into ordinary nodes.
    pub fn detach_instance(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.with_tx("Detach instance", None, |tx| {
            tx.detach_instance(id)?;
            Ok(((), Some(vec![id])))
        })
    }

    /// Swaps an instance to a different main component.
    pub fn swap_instance(
        &mut self,
        id: NodeId,
        new_component_id: NodeId,
    ) -> Result<(), EditorError> {
        self.with_tx("Swap instance", None, |tx| {
            tx.swap_instance(id, new_component_id)?;
            Ok(((), None))
        })
    }

    /// Rebuilds an instance from its main component and reapplies its overrides.
    pub fn sync_instance(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.with_tx("Sync instance", None, |tx| {
            tx.sync_instance(id)?;
            Ok(((), None))
        })
    }

    /// Clears all overrides on an instance and rebuilds it from its main component.
    pub fn reset_instance_overrides(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.with_tx("Reset instance overrides", None, |tx| {
            tx.reset_instance_overrides(id)?;
            Ok(((), None))
        })
    }

    /// Alias for [`Editor::reset_instance_overrides`].
    pub fn reset_overrides(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.reset_instance_overrides(id)
    }

    /// Renames a component node.
    pub fn rename_component(
        &mut self,
        id: NodeId,
        name: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(EditorError::InvalidValue {
                field: "name",
                reason: "component name must not be empty".to_owned(),
            });
        }
        let Some(node) = self.document().get(id) else {
            return Err(EditorError::Document(
                open_pencil_graph::DocumentError::NodeNotFound(id),
            ));
        };
        if node.kind != NodeKind::Component {
            return Err(EditorError::InvalidOperation(format!(
                "node {id} is not a component"
            )));
        }
        self.with_tx("Rename component", None, |tx| {
            tx.rename(id, name)?;
            Ok(((), None))
        })
    }

    /// Syncs every instance of a component from the master.
    pub fn sync_component_instances(&mut self, component_id: NodeId) -> Result<usize, EditorError> {
        let Some(node) = self.document().get(component_id) else {
            return Err(EditorError::Document(
                open_pencil_graph::DocumentError::NodeNotFound(component_id),
            ));
        };
        if node.kind != NodeKind::Component {
            return Err(EditorError::InvalidOperation(format!(
                "node {component_id} is not a component"
            )));
        }
        let instances: Vec<NodeId> = self
            .document()
            .nodes()
            .filter(|node| {
                node.kind == NodeKind::Instance && node.component_id == Some(component_id)
            })
            .map(|node| node.id)
            .collect();
        if instances.is_empty() {
            return Ok(0);
        }
        let count = instances.len();
        self.with_tx("Sync component instances", None, |tx| {
            for instance in &instances {
                if tx.document().contains(*instance) {
                    tx.sync_instance(*instance)?;
                }
            }
            Ok((count, None))
        })
    }
}
