//! Component and instance commands.

use std::collections::BTreeMap;

use open_pencil_graph::{
    Behavior, ComponentPropertyDefinition, ComponentPropertyId, ComponentPropertyType,
    ComponentPropertyValue, NodeId, Point, VariantPropertyDefinition,
};
use smol_str::SmolStr;

use crate::{ApiError, OpenPencilApi};

impl OpenPencilApi {
    /// Converts the selected node into a component or wraps the selection in one.
    pub fn create_component_from_selection(&mut self) -> Result<NodeId, ApiError> {
        Ok(self.editor.create_component_from_selection()?)
    }

    /// Creates a named component from the current selection.
    pub fn create_component_from_selection_named(
        &mut self,
        name: impl Into<String>,
    ) -> Result<NodeId, ApiError> {
        Ok(self
            .editor
            .create_component_from_selection_named(name.into())?)
    }

    /// Wraps the selected components in a component set.
    pub fn create_component_set_from_selection(&mut self) -> Result<NodeId, ApiError> {
        Ok(self.editor.create_component_set_from_selection()?)
    }

    /// Creates an instance of a component on the current page and selects it.
    pub fn create_instance(
        &mut self,
        component: NodeId,
        position: Point,
    ) -> Result<NodeId, ApiError> {
        Ok(self
            .editor
            .create_instance_on_current_page(component, position)?)
    }

    /// Creates an instance of a component under `parent` and selects it.
    pub fn create_instance_in(
        &mut self,
        component: NodeId,
        parent: NodeId,
        position: Point,
    ) -> Result<NodeId, ApiError> {
        Ok(self.editor.create_instance(component, parent, position)?)
    }

    /// Swaps an instance to a different main component.
    pub fn swap_instance(&mut self, instance: NodeId, component: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.swap_instance(instance, component)?)
    }

    /// Rebuilds an instance from its main component and reapplies its overrides.
    pub fn sync_instance(&mut self, instance: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.sync_instance(instance)?)
    }

    /// Syncs every instance of a component from the main component.
    pub fn sync_component_instances(&mut self, component: NodeId) -> Result<usize, ApiError> {
        Ok(self.editor.sync_component_instances(component)?)
    }

    /// Detaches an instance into ordinary nodes.
    pub fn detach_instance(&mut self, instance: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.detach_instance(instance)?)
    }

    /// Clears all overrides on an instance and rebuilds it from its main component.
    pub fn reset_instance_overrides(&mut self, instance: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.reset_instance_overrides(instance)?)
    }

    /// Renames a component node.
    pub fn rename_component(
        &mut self,
        component: NodeId,
        name: impl Into<String>,
    ) -> Result<(), ApiError> {
        Ok(self.editor.rename_component(component, name.into())?)
    }

    /// Creates a component property on a component or component set.
    pub fn create_component_property(
        &mut self,
        target: NodeId,
        name: impl Into<SmolStr>,
        kind: ComponentPropertyType,
        default_value: Option<ComponentPropertyValue>,
        target_node_id: Option<NodeId>,
    ) -> Result<ComponentPropertyId, ApiError> {
        Ok(self.editor.create_component_property(
            target,
            name.into(),
            kind,
            default_value,
            target_node_id,
        )?)
    }

    /// Updates an existing component property definition.
    pub fn update_component_property(
        &mut self,
        target: NodeId,
        definition: ComponentPropertyDefinition,
    ) -> Result<(), ApiError> {
        Ok(self.editor.update_component_property(target, definition)?)
    }

    /// Deletes a component property definition and its values from instances.
    pub fn delete_component_property(
        &mut self,
        target: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<(), ApiError> {
        Ok(self.editor.delete_component_property(target, property_id)?)
    }

    /// Sets a component property value on an instance and applies it.
    pub fn set_instance_property_value(
        &mut self,
        instance: NodeId,
        property_id: &ComponentPropertyId,
        value: ComponentPropertyValue,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_instance_property_value(instance, property_id, value)?)
    }

    /// Clears a component property value on an instance and rebuilds it.
    pub fn clear_instance_property_value(
        &mut self,
        instance: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .clear_instance_property_value(instance, property_id)?)
    }

    /// Sets variant property values that identify a component variant.
    pub fn set_component_variant_properties(
        &mut self,
        component: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_component_variant_properties(component, properties)?)
    }

    /// Sets one variant property value on a component.
    pub fn set_component_variant_property(
        &mut self,
        component: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_component_variant_property(component, name.into(), value.into())?)
    }

    /// Replaces variant property definitions on a component set.
    pub fn set_component_set_variant_definitions(
        &mut self,
        set: NodeId,
        definitions: Vec<VariantPropertyDefinition>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_component_set_variant_definitions(set, definitions)?)
    }

    /// Selects variant properties on an instance and swaps it to the matching variant.
    pub fn set_instance_variant_properties(
        &mut self,
        instance: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_instance_variant_properties(instance, properties)?)
    }

    /// Selects one variant property value on an instance and swaps to the matching variant.
    pub fn set_instance_variant_property(
        &mut self,
        instance: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_instance_variant_property(instance, name.into(), value.into())?)
    }

    /// Marks a container node as a named slot.
    pub fn set_slot_name(
        &mut self,
        id: NodeId,
        slot_name: impl Into<SmolStr>,
    ) -> Result<(), ApiError> {
        Ok(self.editor.set_slot_name(id, slot_name.into())?)
    }

    /// Clears a slot marker from a node.
    pub fn clear_slot_name(&mut self, id: NodeId) -> Result<(), ApiError> {
        Ok(self.editor.clear_slot_name(id)?)
    }

    /// Replaces the content of a named slot on an instance.
    pub fn set_instance_slot_content(
        &mut self,
        instance: NodeId,
        slot_name: impl Into<SmolStr>,
        content_ids: &[NodeId],
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_instance_slot_content(instance, slot_name.into(), content_ids)?)
    }

    /// Inserts one node as additional content of a named slot on an instance.
    pub fn insert_into_instance_slot(
        &mut self,
        instance: NodeId,
        slot_name: impl Into<SmolStr>,
        content_id: NodeId,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .insert_into_instance_slot(instance, slot_name.into(), content_id)?)
    }

    /// Replaces the behaviors attached to a node.
    pub fn set_behaviors(&mut self, id: NodeId, behaviors: Vec<Behavior>) -> Result<(), ApiError> {
        Ok(self.editor.set_behaviors(id, behaviors)?)
    }
}
