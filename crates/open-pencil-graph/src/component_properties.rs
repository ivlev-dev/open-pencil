//! Component property definitions and instance property values.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{ChangeSet, Document, DocumentError, NodeField, NodeId, NodeKind, Transaction};

/// Identifier of a component property.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ComponentPropertyId(SmolStr);

impl ComponentPropertyId {
    /// Creates an identifier from a string-like value.
    #[must_use]
    pub fn new(id: impl Into<SmolStr>) -> Self {
        Self(id.into())
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ComponentPropertyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ComponentPropertyId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<SmolStr> for ComponentPropertyId {
    fn from(value: SmolStr) -> Self {
        Self(value)
    }
}

/// Type of a component property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentPropertyType {
    /// Free-form text.
    Text,
    /// Boolean flag.
    Boolean,
    /// Instance swap target.
    InstanceSwap,
    /// Variant selection.
    Variant,
}

impl ComponentPropertyType {
    /// Default value for a property of this type.
    #[must_use]
    pub fn default_value(self) -> ComponentPropertyValue {
        match self {
            Self::Text => ComponentPropertyValue::Text(SmolStr::default()),
            Self::Boolean => ComponentPropertyValue::Boolean(false),
            Self::InstanceSwap => ComponentPropertyValue::InstanceSwap(None),
            Self::Variant => ComponentPropertyValue::Variant(SmolStr::default()),
        }
    }
}

/// Value of a component property.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentPropertyValue {
    /// Text content.
    Text(SmolStr),
    /// Boolean value.
    Boolean(bool),
    /// Swapped component identifier.
    InstanceSwap(Option<NodeId>),
    /// Selected variant value.
    Variant(SmolStr),
}

impl ComponentPropertyValue {
    /// Returns whether this value matches the declared property type.
    #[must_use]
    pub const fn matches_type(&self, kind: ComponentPropertyType) -> bool {
        matches!(
            (self, kind),
            (Self::Text(_), ComponentPropertyType::Text)
                | (Self::Boolean(_), ComponentPropertyType::Boolean)
                | (Self::InstanceSwap(_), ComponentPropertyType::InstanceSwap)
                | (Self::Variant(_), ComponentPropertyType::Variant)
        )
    }

    /// Returns the property type of this value.
    #[must_use]
    pub const fn kind(&self) -> ComponentPropertyType {
        match self {
            Self::Text(_) => ComponentPropertyType::Text,
            Self::Boolean(_) => ComponentPropertyType::Boolean,
            Self::InstanceSwap(_) => ComponentPropertyType::InstanceSwap,
            Self::Variant(_) => ComponentPropertyType::Variant,
        }
    }
}

/// Definition of a component property on a component or component set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentPropertyDefinition {
    /// Stable property identifier.
    pub id: ComponentPropertyId,
    /// Display name.
    pub name: SmolStr,
    /// Property type.
    pub kind: ComponentPropertyType,
    /// Default value used when an instance does not override the property.
    #[serde(default)]
    pub default_value: Option<ComponentPropertyValue>,
    /// Source node inside the component affected by this property.
    #[serde(default)]
    pub target_node_id: Option<NodeId>,
}

impl ComponentPropertyDefinition {
    /// Creates a property definition.
    #[must_use]
    pub fn new(
        id: ComponentPropertyId,
        name: impl Into<SmolStr>,
        kind: ComponentPropertyType,
        default_value: Option<ComponentPropertyValue>,
        target_node_id: Option<NodeId>,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            default_value,
            target_node_id,
        }
    }
}

pub(crate) fn next_component_property_id(doc: &Document) -> ComponentPropertyId {
    let mut max = 0u64;
    for node in doc.nodes() {
        for definition in &node.component_properties {
            if let Some(suffix) = definition
                .id
                .as_str()
                .strip_prefix('p')
                .and_then(|value| value.parse::<u64>().ok())
            {
                max = max.max(suffix);
            }
        }
    }
    ComponentPropertyId::new(format!("p{}", max.saturating_add(1)))
}

fn validate_definition(
    definition: &ComponentPropertyDefinition,
    existing: &[ComponentPropertyDefinition],
) -> Result<(), DocumentError> {
    if definition.name.trim().is_empty() {
        return Err(DocumentError::InvalidValue {
            field: "name",
            reason: "component property name must not be empty".to_owned(),
        });
    }
    if existing
        .iter()
        .any(|candidate| candidate.id != definition.id && candidate.name == definition.name)
    {
        return Err(DocumentError::InvalidValue {
            field: "name",
            reason: format!("component property {} already exists", definition.name),
        });
    }
    if let Some(default_value) = &definition.default_value
        && !default_value.matches_type(definition.kind)
    {
        return Err(DocumentError::InvalidValue {
            field: "default_value",
            reason: "default value does not match component property type".to_owned(),
        });
    }
    Ok(())
}

fn validate_target(doc: &Document, target: NodeId) -> Result<(), DocumentError> {
    let node = doc.get(target).ok_or(DocumentError::NodeNotFound(target))?;
    if !matches!(node.kind, NodeKind::Component | NodeKind::ComponentSet) {
        return Err(DocumentError::InvalidInstanceOperation {
            reason: format!("node {target} is not a component or component set"),
        });
    }
    Ok(())
}

fn content_matches(current: Option<&crate::TextPayload>, desired: &str) -> bool {
    current.is_some_and(|payload| payload.content.as_ref() == desired)
}

impl Document {
    /// Returns effective component property definitions for a component, component set, or instance.
    #[must_use]
    pub fn component_property_definitions(&self, node: NodeId) -> Vec<ComponentPropertyDefinition> {
        let Some(current) = self.get(node) else {
            return Vec::new();
        };
        match current.kind {
            NodeKind::Component => {
                let mut definitions = BTreeMap::new();
                if let Some(set_id) = current.component_set_id
                    && let Some(set) = self.get(set_id)
                    && set.kind == NodeKind::ComponentSet
                {
                    for definition in &set.component_properties {
                        definitions.insert(definition.id.clone(), definition.clone());
                    }
                }
                for definition in &current.component_properties {
                    definitions.insert(definition.id.clone(), definition.clone());
                }
                definitions.into_values().collect()
            }
            NodeKind::ComponentSet => current.component_properties.clone(),
            NodeKind::Instance => current.component_id.map_or_else(Vec::new, |component| {
                self.component_property_definitions(component)
            }),
            _ => Vec::new(),
        }
    }

    fn component_instance_ids(&self, target: NodeId) -> BTreeSet<NodeId> {
        let mut components = BTreeSet::new();
        if let Some(node) = self.get(target) {
            match node.kind {
                NodeKind::Component => {
                    components.insert(target);
                }
                NodeKind::ComponentSet => {
                    for id in self.subtree_preorder(target) {
                        if id != target
                            && self
                                .get(id)
                                .is_some_and(|candidate| candidate.kind == NodeKind::Component)
                        {
                            components.insert(id);
                        }
                    }
                }
                _ => {}
            }
        }
        self.nodes()
            .filter(|node| {
                node.kind == NodeKind::Instance
                    && node
                        .component_id
                        .is_some_and(|component| components.contains(&component))
            })
            .map(|node| node.id)
            .collect()
    }
}

impl Transaction<'_> {
    fn replace_component_properties(
        &mut self,
        target: NodeId,
        after: Vec<ComponentPropertyDefinition>,
    ) -> Result<(), DocumentError> {
        let before = self.node(target)?.component_properties.clone();
        if before == after {
            return Ok(());
        }
        self.doc.node_mut(target)?.component_properties = after.clone();
        self.record_field(
            target,
            NodeField::ComponentProperties(before),
            NodeField::ComponentProperties(after),
        )
    }

    fn replace_property_values(
        &mut self,
        instance_id: NodeId,
        after: BTreeMap<ComponentPropertyId, ComponentPropertyValue>,
    ) -> Result<(), DocumentError> {
        let before = self.node(instance_id)?.component_property_values.clone();
        if before == after {
            return Ok(());
        }
        self.doc.node_mut(instance_id)?.component_property_values = after.clone();
        self.record_field(
            instance_id,
            NodeField::ComponentPropertyValues(before),
            NodeField::ComponentPropertyValues(after),
        )
    }

    /// Creates a component property on a component or component set.
    pub fn create_component_property(
        &mut self,
        target: NodeId,
        name: impl Into<SmolStr>,
        kind: ComponentPropertyType,
        default_value: Option<ComponentPropertyValue>,
        target_node_id: Option<NodeId>,
    ) -> Result<ComponentPropertyId, DocumentError> {
        validate_target(self.doc, target)?;
        if let Some(node_id) = target_node_id
            && !self.doc.contains(node_id)
        {
            return Err(DocumentError::NodeNotFound(node_id));
        }
        let name = name.into();
        let default_value = Some(match default_value {
            Some(value) => {
                if !value.matches_type(kind) {
                    return Err(DocumentError::InvalidValue {
                        field: "default_value",
                        reason: "default value does not match component property type".to_owned(),
                    });
                }
                value
            }
            None => kind.default_value(),
        });
        let id = next_component_property_id(self.doc);
        let definition =
            ComponentPropertyDefinition::new(id.clone(), name, kind, default_value, target_node_id);
        let before = self.node(target)?.component_properties.clone();
        validate_definition(&definition, &before)?;
        let mut after = before;
        after.push(definition);
        self.replace_component_properties(target, after)?;
        Ok(id)
    }

    /// Updates an existing component property definition.
    pub fn update_component_property(
        &mut self,
        target: NodeId,
        definition: ComponentPropertyDefinition,
    ) -> Result<(), DocumentError> {
        validate_target(self.doc, target)?;
        if let Some(node_id) = definition.target_node_id
            && !self.doc.contains(node_id)
        {
            return Err(DocumentError::NodeNotFound(node_id));
        }
        let before = self.node(target)?.component_properties.clone();
        validate_definition(&definition, &before)?;
        let Some(index) = before
            .iter()
            .position(|candidate| candidate.id == definition.id)
        else {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("component property {} does not exist", definition.id),
            });
        };
        let mut after = before;
        after[index] = definition;
        self.replace_component_properties(target, after)
    }

    /// Deletes a component property and removes its values from instances.
    pub fn delete_component_property(
        &mut self,
        target: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<(), DocumentError> {
        validate_target(self.doc, target)?;
        let before = self.node(target)?.component_properties.clone();
        if !before
            .iter()
            .any(|definition| definition.id == *property_id)
        {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("component property {property_id} does not exist"),
            });
        }
        let after: Vec<ComponentPropertyDefinition> = before
            .into_iter()
            .filter(|definition| definition.id != *property_id)
            .collect();
        self.replace_component_properties(target, after)?;
        let mut affected = self.doc.component_instance_ids(target);
        for node in self.doc.nodes() {
            if node.kind == NodeKind::Instance
                && node.component_property_values.contains_key(property_id)
            {
                affected.insert(node.id);
            }
        }
        for instance in affected {
            if !self.doc.contains(instance) {
                continue;
            }
            let node = self.node(instance)?.clone();
            if node.kind != NodeKind::Instance {
                continue;
            }
            if node.component_property_values.contains_key(property_id) {
                let mut values = node.component_property_values;
                values.remove(property_id);
                self.replace_property_values(instance, values)?;
            }
            if self.node(instance)?.kind == NodeKind::Instance {
                self.rebuild_instance(instance)?;
            }
        }
        Ok(())
    }

    /// Sets a component property value on an instance and applies it.
    pub fn set_instance_property_value(
        &mut self,
        instance_id: NodeId,
        property_id: &ComponentPropertyId,
        value: ComponentPropertyValue,
    ) -> Result<(), DocumentError> {
        let node = self.node(instance_id)?.clone();
        if node.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        let component_id =
            node.component_id
                .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                    reason: format!("instance {instance_id} has no main component"),
                })?;
        let definition = self
            .doc
            .component_property_definitions(component_id)
            .into_iter()
            .find(|definition| definition.id == *property_id)
            .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                reason: format!("component property {property_id} is not defined"),
            })?;
        if !value.matches_type(definition.kind) {
            return Err(DocumentError::InvalidValue {
                field: "component_property",
                reason: "value does not match component property type".to_owned(),
            });
        }
        let mut values = node.component_property_values;
        values.insert(property_id.clone(), value);
        self.replace_property_values(instance_id, values)?;
        self.apply_instance_component_properties(instance_id)
    }

    /// Clears one component property value on an instance and rebuilds it.
    pub fn clear_instance_property_value(
        &mut self,
        instance_id: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<(), DocumentError> {
        let node = self.node(instance_id)?.clone();
        if node.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        if node.component_property_values.contains_key(property_id) {
            let mut values = node.component_property_values;
            values.remove(property_id);
            self.replace_property_values(instance_id, values)?;
        }
        self.rebuild_instance(instance_id)
    }

    fn find_property_target(
        &self,
        instance_id: NodeId,
        component_id: NodeId,
        target_source: NodeId,
    ) -> Option<NodeId> {
        if target_source == component_id || target_source == instance_id {
            return Some(instance_id);
        }
        for id in self.doc.subtree_preorder(instance_id).skip(1) {
            if let Some(node) = self.doc.get(id)
                && (node.source_id == Some(target_source) || node.id == target_source)
            {
                return Some(id);
            }
        }
        None
    }

    fn apply_component_property_value(
        &mut self,
        instance_id: NodeId,
        component_id: NodeId,
        definition: &ComponentPropertyDefinition,
        value: &ComponentPropertyValue,
    ) -> Result<(), DocumentError> {
        let target = match definition.target_node_id {
            Some(source) => self.find_property_target(instance_id, component_id, source),
            None if definition.kind == ComponentPropertyType::Boolean => Some(instance_id),
            None if definition.kind == ComponentPropertyType::Text => self
                .doc
                .get(instance_id)
                .filter(|node| node.kind.supports_text())
                .map(|node| node.id),
            None => None,
        };
        let Some(target) = target else {
            return Ok(());
        };
        match (definition.kind, value) {
            (ComponentPropertyType::Text, ComponentPropertyValue::Text(text)) => {
                let Some(node) = self.doc.get(target).cloned() else {
                    return Ok(());
                };
                if !node.kind.supports_text()
                    || content_matches(node.text.as_deref(), text.as_str())
                {
                    return Ok(());
                }
                let before = node.text;
                let mut payload = before.as_deref().cloned().unwrap_or_default();
                payload.content = std::sync::Arc::from(text.as_str());
                let after = Some(Box::new(payload));
                self.doc.node_mut(target)?.text = after.clone();
                self.record_raw_field(target, NodeField::Text(before), NodeField::Text(after))?;
            }
            (ComponentPropertyType::Boolean, ComponentPropertyValue::Boolean(visible)) => {
                let Some(node) = self.doc.get(target) else {
                    return Ok(());
                };
                let before = node.visible;
                if before == *visible {
                    return Ok(());
                }
                self.doc.node_mut(target)?.visible = *visible;
                self.record_raw_field(
                    target,
                    NodeField::Visible(before),
                    NodeField::Visible(*visible),
                )?;
            }
            (
                ComponentPropertyType::InstanceSwap,
                ComponentPropertyValue::InstanceSwap(Some(component)),
            ) => {
                if target == instance_id {
                    return Ok(());
                }
                let Some(node) = self.doc.get(target).cloned() else {
                    return Ok(());
                };
                if node.kind != NodeKind::Instance || node.component_id == Some(*component) {
                    return Ok(());
                }
                let Some(new_component) = self.doc.get(*component) else {
                    return Err(DocumentError::NodeNotFound(*component));
                };
                if new_component.kind != NodeKind::Component {
                    return Err(DocumentError::InvalidInstanceOperation {
                        reason: format!("node {component} is not a component"),
                    });
                }
                self.swap_instance(target, *component)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn apply_properties_to_descendants(&mut self, parent: NodeId) -> Result<(), DocumentError> {
        let children = self
            .doc
            .get(parent)
            .map_or_else(Vec::new, |node| node.children.clone());
        for child in children {
            let Some(node) = self.doc.get(child) else {
                continue;
            };
            if node.kind == NodeKind::Instance {
                self.apply_instance_component_properties(child)?;
            } else {
                self.apply_properties_to_descendants(child)?;
            }
        }
        Ok(())
    }

    pub(crate) fn apply_instance_component_properties(
        &mut self,
        instance_id: NodeId,
    ) -> Result<(), DocumentError> {
        let Some(instance) = self.doc.get(instance_id).cloned() else {
            return Ok(());
        };
        if instance.kind != NodeKind::Instance {
            return Ok(());
        }
        if let Some(component_id) = instance.component_id {
            let definitions = self.doc.component_property_definitions(component_id);
            for definition in definitions {
                let value = instance
                    .component_property_values
                    .get(&definition.id)
                    .cloned()
                    .or_else(|| definition.default_value.clone());
                let Some(value) = value else {
                    continue;
                };
                if !value.matches_type(definition.kind) {
                    continue;
                }
                self.apply_component_property_value(
                    instance_id,
                    component_id,
                    &definition,
                    &value,
                )?;
            }
        }
        self.apply_properties_to_descendants(instance_id)
    }
}

impl Document {
    /// Creates a component property and commits the transaction.
    pub fn create_component_property(
        &mut self,
        target: NodeId,
        name: impl Into<SmolStr>,
        kind: ComponentPropertyType,
        default_value: Option<ComponentPropertyValue>,
        target_node_id: Option<NodeId>,
    ) -> Result<(ComponentPropertyId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_component_property(target, name, kind, default_value, target_node_id)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Updates a component property and commits the transaction.
    pub fn update_component_property(
        &mut self,
        target: NodeId,
        definition: ComponentPropertyDefinition,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.update_component_property(target, definition)?;
        tx.commit()
    }

    /// Deletes a component property and commits the transaction.
    pub fn delete_component_property(
        &mut self,
        target: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.delete_component_property(target, property_id)?;
        tx.commit()
    }

    /// Sets an instance component property value and commits the transaction.
    pub fn set_instance_property_value(
        &mut self,
        instance: NodeId,
        property_id: &ComponentPropertyId,
        value: ComponentPropertyValue,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_instance_property_value(instance, property_id, value)?;
        tx.commit()
    }

    /// Clears an instance component property value and commits the transaction.
    pub fn clear_instance_property_value(
        &mut self,
        instance: NodeId,
        property_id: &ComponentPropertyId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.clear_instance_property_value(instance, property_id)?;
        tx.commit()
    }
}
