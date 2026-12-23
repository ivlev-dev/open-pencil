//! Component variants, component set variant definitions, and variant selection.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{ChangeSet, Document, DocumentError, NodeField, NodeId, NodeKind, Transaction};

/// Definition of one variant axis on a component set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariantPropertyDefinition {
    /// Variant property name.
    pub name: SmolStr,
    /// Known values for the property.
    #[serde(default)]
    pub values: Vec<SmolStr>,
    /// Default value selected when a variant does not specify the property.
    #[serde(default)]
    pub default_value: Option<SmolStr>,
}

impl VariantPropertyDefinition {
    /// Creates a variant property definition.
    #[must_use]
    pub fn new(
        name: impl Into<SmolStr>,
        values: impl IntoIterator<Item = SmolStr>,
        default_value: Option<SmolStr>,
    ) -> Self {
        Self {
            name: name.into(),
            values: values.into_iter().collect(),
            default_value,
        }
    }
}

fn validate_variant_definitions(
    definitions: &[VariantPropertyDefinition],
) -> Result<(), DocumentError> {
    let mut names = BTreeSet::new();
    for definition in definitions {
        if definition.name.trim().is_empty() {
            return Err(DocumentError::InvalidValue {
                field: "variant_property",
                reason: "variant property name must not be empty".to_owned(),
            });
        }
        if !names.insert(definition.name.clone()) {
            return Err(DocumentError::InvalidValue {
                field: "variant_property",
                reason: format!("variant property {} is duplicated", definition.name),
            });
        }
        if definition
            .values
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(DocumentError::InvalidValue {
                field: "variant_property",
                reason: "variant property values must not be empty".to_owned(),
            });
        }
        if let Some(default_value) = &definition.default_value
            && !definition.values.contains(default_value)
        {
            return Err(DocumentError::InvalidValue {
                field: "variant_property",
                reason: "default variant value must be one of the property values".to_owned(),
            });
        }
    }
    Ok(())
}

fn validate_variant_properties(
    properties: &BTreeMap<SmolStr, SmolStr>,
) -> Result<(), DocumentError> {
    for (name, value) in properties {
        if name.trim().is_empty() || value.trim().is_empty() {
            return Err(DocumentError::InvalidValue {
                field: "variant_properties",
                reason: "variant property names and values must not be empty".to_owned(),
            });
        }
    }
    Ok(())
}

impl Document {
    /// Finds the component inside `component`'s set whose variant properties match `properties`.
    #[must_use]
    pub fn find_variant_component(
        &self,
        component: NodeId,
        properties: &BTreeMap<SmolStr, SmolStr>,
    ) -> Option<NodeId> {
        let node = self.get(component)?;
        if node.kind != NodeKind::Component {
            return None;
        }
        if properties.is_empty() {
            return Some(component);
        }
        let Some(set_id) = node.component_set_id else {
            return (node.variant_properties == *properties).then_some(component);
        };
        let set = self.get(set_id)?;
        if set.kind != NodeKind::ComponentSet {
            return None;
        }
        let candidates: Vec<NodeId> = self
            .subtree_preorder(set_id)
            .skip(1)
            .filter(|id| {
                self.get(*id)
                    .is_some_and(|candidate| candidate.kind == NodeKind::Component)
            })
            .collect();
        if let Some(exact) = candidates.iter().copied().find(|id| {
            self.get(*id)
                .is_some_and(|candidate| candidate.variant_properties == *properties)
        }) {
            return Some(exact);
        }
        candidates.into_iter().find(|id| {
            self.get(*id).is_some_and(|candidate| {
                properties.iter().all(|(name, value)| {
                    candidate
                        .variant_properties
                        .get(name)
                        .is_some_and(|candidate_value| candidate_value == value)
                })
            })
        })
    }
}

impl Transaction<'_> {
    pub(crate) fn refresh_component_set_variant_definitions(
        &mut self,
        set_id: NodeId,
    ) -> Result<(), DocumentError> {
        if !self.doc.contains(set_id) {
            return Ok(());
        }
        let set = self.node(set_id)?.clone();
        if set.kind != NodeKind::ComponentSet {
            return Ok(());
        }
        let mut existing: BTreeMap<SmolStr, VariantPropertyDefinition> = set
            .variant_definitions
            .into_iter()
            .map(|definition| (definition.name.clone(), definition))
            .collect();
        let mut values: BTreeMap<SmolStr, BTreeSet<SmolStr>> = BTreeMap::new();
        for id in self.doc.subtree_preorder(set_id).skip(1) {
            let Some(node) = self.doc.get(id) else {
                continue;
            };
            if node.kind != NodeKind::Component {
                continue;
            }
            for (name, value) in &node.variant_properties {
                values
                    .entry(name.clone())
                    .or_default()
                    .insert(value.clone());
            }
        }
        let names: BTreeSet<SmolStr> = existing
            .keys()
            .cloned()
            .chain(values.keys().cloned())
            .collect();
        let mut definitions = Vec::with_capacity(names.len());
        for name in names {
            let mut property_values: BTreeSet<SmolStr> = values.remove(&name).unwrap_or_default();
            if let Some(previous) = existing.remove(&name) {
                for value in previous.values {
                    property_values.insert(value);
                }
                let default_value = previous
                    .default_value
                    .filter(|value| property_values.contains(value))
                    .or_else(|| property_values.iter().next().cloned());
                definitions.push(VariantPropertyDefinition {
                    name,
                    values: property_values.into_iter().collect(),
                    default_value,
                });
            } else {
                let default_value = property_values.iter().next().cloned();
                definitions.push(VariantPropertyDefinition {
                    name,
                    values: property_values.into_iter().collect(),
                    default_value,
                });
            }
        }
        let before = self.node(set_id)?.variant_definitions.clone();
        if before == definitions {
            return Ok(());
        }
        self.doc.node_mut(set_id)?.variant_definitions = definitions.clone();
        self.record_raw_field(
            set_id,
            NodeField::VariantDefinitions(before),
            NodeField::VariantDefinitions(definitions),
        )
    }

    /// Sets the variant property values that identify a component variant.
    pub fn set_component_variant_properties(
        &mut self,
        component_id: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<(), DocumentError> {
        let node = self.node(component_id)?.clone();
        if node.kind != NodeKind::Component {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {component_id} is not a component"),
            });
        }
        validate_variant_properties(&properties)?;
        if node.variant_properties == properties {
            return Ok(());
        }
        self.doc.node_mut(component_id)?.variant_properties = properties.clone();
        self.record_field(
            component_id,
            NodeField::VariantProperties(node.variant_properties),
            NodeField::VariantProperties(properties),
        )?;
        if let Some(set_id) = node.component_set_id {
            self.refresh_component_set_variant_definitions(set_id)?;
        }
        Ok(())
    }

    /// Sets one variant property value on a component.
    pub fn set_component_variant_property(
        &mut self,
        component_id: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), DocumentError> {
        let mut properties = self.node(component_id)?.variant_properties.clone();
        properties.insert(name.into(), value.into());
        self.set_component_variant_properties(component_id, properties)
    }

    /// Replaces the variant property definitions on a component set.
    pub fn set_component_set_variant_definitions(
        &mut self,
        set_id: NodeId,
        definitions: Vec<VariantPropertyDefinition>,
    ) -> Result<(), DocumentError> {
        let node = self.node(set_id)?.clone();
        if node.kind != NodeKind::ComponentSet {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {set_id} is not a component set"),
            });
        }
        validate_variant_definitions(&definitions)?;
        if node.variant_definitions == definitions {
            return Ok(());
        }
        self.doc.node_mut(set_id)?.variant_definitions = definitions.clone();
        self.record_field(
            set_id,
            NodeField::VariantDefinitions(node.variant_definitions),
            NodeField::VariantDefinitions(definitions),
        )
    }

    /// Adds or updates one variant property definition on a component set.
    pub fn add_component_set_variant_property(
        &mut self,
        set_id: NodeId,
        name: impl Into<SmolStr>,
        values: Vec<SmolStr>,
        default_value: Option<SmolStr>,
    ) -> Result<(), DocumentError> {
        let name = name.into();
        let mut definitions = self.node(set_id)?.variant_definitions.clone();
        let definition = VariantPropertyDefinition {
            name: name.clone(),
            values,
            default_value,
        };
        if let Some(existing) = definitions
            .iter_mut()
            .find(|candidate| candidate.name == name)
        {
            *existing = definition;
        } else {
            definitions.push(definition);
        }
        self.set_component_set_variant_definitions(set_id, definitions)
    }

    /// Selects variant properties on an instance and swaps it to the matching variant.
    pub fn set_instance_variant_properties(
        &mut self,
        instance_id: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<(), DocumentError> {
        let node = self.node(instance_id)?.clone();
        if node.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        validate_variant_properties(&properties)?;
        let component_id =
            node.component_id
                .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                    reason: format!("instance {instance_id} has no main component"),
                })?;
        let target = self
            .doc
            .find_variant_component(component_id, &properties)
            .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                reason: format!(
                    "no variant of component {component_id} matches the requested properties"
                ),
            })?;
        if target != component_id {
            self.swap_instance(instance_id, target)?;
        }
        let target_properties = self.node(target)?.variant_properties.clone();
        let desired = if target_properties == properties {
            properties
        } else {
            target_properties
        };
        let current = self.node(instance_id)?.variant_properties.clone();
        if current != desired {
            self.doc.node_mut(instance_id)?.variant_properties = desired.clone();
            self.record_field(
                instance_id,
                NodeField::VariantProperties(current),
                NodeField::VariantProperties(desired),
            )?;
        }
        Ok(())
    }

    /// Selects one variant property value on an instance and swaps to the matching variant.
    pub fn set_instance_variant_property(
        &mut self,
        instance_id: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), DocumentError> {
        let mut properties = self.node(instance_id)?.variant_properties.clone();
        properties.insert(name.into(), value.into());
        self.set_instance_variant_properties(instance_id, properties)
    }
}

impl Document {
    /// Sets variant properties on a component and commits the transaction.
    pub fn set_component_variant_properties(
        &mut self,
        component: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_component_variant_properties(component, properties)?;
        tx.commit()
    }

    /// Sets one variant property on a component and commits the transaction.
    pub fn set_component_variant_property(
        &mut self,
        component: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_component_variant_property(component, name, value)?;
        tx.commit()
    }

    /// Replaces variant definitions on a component set and commits the transaction.
    pub fn set_component_set_variant_definitions(
        &mut self,
        set: NodeId,
        definitions: Vec<VariantPropertyDefinition>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_component_set_variant_definitions(set, definitions)?;
        tx.commit()
    }

    /// Adds a variant property definition on a component set and commits the transaction.
    pub fn add_component_set_variant_property(
        &mut self,
        set: NodeId,
        name: impl Into<SmolStr>,
        values: Vec<SmolStr>,
        default_value: Option<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.add_component_set_variant_property(set, name, values, default_value)?;
        tx.commit()
    }

    /// Sets variant properties on an instance and commits the transaction.
    pub fn set_instance_variant_properties(
        &mut self,
        instance: NodeId,
        properties: BTreeMap<SmolStr, SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_instance_variant_properties(instance, properties)?;
        tx.commit()
    }

    /// Sets one variant property on an instance and commits the transaction.
    pub fn set_instance_variant_property(
        &mut self,
        instance: NodeId,
        name: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_instance_variant_property(instance, name, value)?;
        tx.commit()
    }
}
