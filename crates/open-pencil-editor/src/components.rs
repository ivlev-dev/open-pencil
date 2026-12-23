//! Undoable editor commands for components, instances, component sets, and overrides.

use std::collections::BTreeMap;

use open_pencil_graph::{
    Behavior, ComponentPropertyDefinition, ComponentPropertyId, ComponentPropertyType,
    ComponentPropertyValue, NodeId, NodeKind, Point, VariantPropertyDefinition,
};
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

    /// Creates a component property on a component or component set.
    pub fn create_component_property(
        &mut self,
        target: NodeId,
        name: impl Into<SmolStr>,
        kind: ComponentPropertyType,
        default_value: Option<ComponentPropertyValue>,
        target_node_id: Option<NodeId>,
    ) -> Result<ComponentPropertyId, EditorError> {
        let name = name.into();
        self.with_tx("Create component property", None, |tx| {
            let id = tx.create_component_property(
                target,
                name.clone(),
                kind,
                default_value,
                target_node_id,
            )?;
            Ok((id, None))
        })
    }

    /// Updates an existing component property definition.
    pub fn update_component_property(
        &mut self,
        target: NodeId,
        definition: ComponentPropertyDefinition,
    ) -> Result<(), EditorError> {
        self.with_tx("Update component property", None, |tx| {
            tx.update_component_property(target, definition)?;
            Ok(((), None))
        })
    }

    /// Deletes a component property definition and its values from instances.
    pub fn delete_component_property(
        &mut self,
        target: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<(), EditorError> {
        let property_id = property_id.clone();
        self.with_tx("Delete component property", None, |tx| {
            tx.delete_component_property(target, &property_id)?;
            Ok(((), None))
        })
    }

    /// Sets a component property value on an instance and applies it.
    pub fn set_instance_property_value(
        &mut self,
        instance: NodeId,
        property_id: &ComponentPropertyId,
        value: ComponentPropertyValue,
    ) -> Result<(), EditorError> {
        let property_id = property_id.clone();
        self.with_tx("Set component property", None, |tx| {
            tx.set_instance_property_value(instance, &property_id, value)?;
            Ok(((), None))
        })
    }

    /// Clears a component property value on an instance and rebuilds it.
    pub fn clear_instance_property_value(
        &mut self,
        instance: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<(), EditorError> {
        let property_id = property_id.clone();
        self.with_tx("Clear component property", None, |tx| {
            tx.clear_instance_property_value(instance, &property_id)?;
            Ok(((), None))
        })
    }

    /// Sets variant property values that identify a component variant.
    pub fn set_component_variant_properties(
        &mut self,
        component: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<(), EditorError> {
        self.with_tx("Set variant properties", None, |tx| {
            tx.set_component_variant_properties(component, properties)?;
            Ok(((), None))
        })
    }

    /// Sets one variant property value on a component.
    pub fn set_component_variant_property(
        &mut self,
        component: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let name = name.into();
        let value = value.into();
        self.with_tx("Set variant property", None, |tx| {
            tx.set_component_variant_property(component, name, value)?;
            Ok(((), None))
        })
    }

    /// Replaces the variant property definitions on a component set.
    pub fn set_component_set_variant_definitions(
        &mut self,
        set: NodeId,
        definitions: Vec<VariantPropertyDefinition>,
    ) -> Result<(), EditorError> {
        self.with_tx("Set component set variants", None, |tx| {
            tx.set_component_set_variant_definitions(set, definitions)?;
            Ok(((), None))
        })
    }

    /// Adds or updates one variant property definition on a component set.
    pub fn add_component_set_variant_property(
        &mut self,
        set: NodeId,
        name: impl Into<SmolStr>,
        values: Vec<SmolStr>,
        default_value: Option<SmolStr>,
    ) -> Result<(), EditorError> {
        let name = name.into();
        self.with_tx("Add variant property", None, |tx| {
            tx.add_component_set_variant_property(set, name, values, default_value)?;
            Ok(((), None))
        })
    }

    /// Selects variant properties on an instance and swaps it to the matching variant.
    pub fn set_instance_variant_properties(
        &mut self,
        instance: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<(), EditorError> {
        self.with_tx("Set instance variant", None, |tx| {
            tx.set_instance_variant_properties(instance, properties)?;
            Ok(((), None))
        })
    }

    /// Selects one variant property value on an instance and swaps to the matching variant.
    pub fn set_instance_variant_property(
        &mut self,
        instance: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let name = name.into();
        let value = value.into();
        self.with_tx("Set instance variant", None, |tx| {
            tx.set_instance_variant_property(instance, name, value)?;
            Ok(((), None))
        })
    }

    /// Marks a container node as a named slot.
    pub fn set_slot_name(
        &mut self,
        id: NodeId,
        slot_name: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let slot_name = slot_name.into();
        self.with_tx("Set slot", None, |tx| {
            tx.set_slot_name(id, slot_name)?;
            Ok(((), None))
        })
    }

    /// Clears a slot marker from a node.
    pub fn clear_slot_name(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.with_tx("Clear slot", None, |tx| {
            tx.clear_slot_name(id)?;
            Ok(((), None))
        })
    }

    /// Replaces the content of a named slot on an instance.
    pub fn set_instance_slot_content(
        &mut self,
        instance: NodeId,
        slot_name: impl Into<SmolStr>,
        content_ids: &[NodeId],
    ) -> Result<(), EditorError> {
        let slot_name = slot_name.into();
        let content_ids = content_ids.to_vec();
        self.with_tx("Set slot content", None, |tx| {
            tx.set_instance_slot_content(instance, slot_name, &content_ids)?;
            Ok(((), None))
        })
    }

    /// Inserts one node as additional content of a named slot on an instance.
    pub fn insert_into_instance_slot(
        &mut self,
        instance: NodeId,
        slot_name: impl Into<SmolStr>,
        content_id: NodeId,
    ) -> Result<(), EditorError> {
        let slot_name = slot_name.into();
        self.with_tx("Insert slot content", None, |tx| {
            tx.insert_into_instance_slot(instance, slot_name, content_id)?;
            Ok(((), None))
        })
    }

    /// Replaces the behaviors attached to a node.
    pub fn set_behaviors(
        &mut self,
        id: NodeId,
        behaviors: Vec<Behavior>,
    ) -> Result<(), EditorError> {
        self.with_tx("Set behaviors", None, |tx| {
            tx.set_behaviors(id, behaviors)?;
            Ok(((), None))
        })
    }
}
