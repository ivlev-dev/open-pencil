//! Component behaviors stored on components and instances.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{ChangeSet, DataValue, Document, DocumentError, NodeField, NodeId, Transaction};

/// A minimal declarative behavior attached to a component or instance.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Behavior {
    /// Stable behavior identifier.
    pub id: SmolStr,
    /// Display name.
    pub name: SmolStr,
    /// Event or trigger name.
    pub trigger: SmolStr,
    /// Action name.
    pub action: SmolStr,
    /// Whether the behavior is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Opaque behavior parameters.
    #[serde(default)]
    pub parameters: BTreeMap<SmolStr, DataValue>,
}

impl Behavior {
    /// Creates a behavior.
    #[must_use]
    pub fn new(
        id: impl Into<SmolStr>,
        name: impl Into<SmolStr>,
        trigger: impl Into<SmolStr>,
        action: impl Into<SmolStr>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            trigger: trigger.into(),
            action: action.into(),
            enabled: true,
            parameters: BTreeMap::new(),
        }
    }

    /// Returns whether the behavior identifiers are non-empty.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.name.trim().is_empty()
            && !self.trigger.trim().is_empty()
            && !self.action.trim().is_empty()
    }
}

impl Transaction<'_> {
    /// Replaces the behaviors attached to a node.
    pub fn set_behaviors(
        &mut self,
        id: NodeId,
        behaviors: Vec<Behavior>,
    ) -> Result<(), DocumentError> {
        if behaviors.iter().any(|behavior| !behavior.is_valid()) {
            return Err(DocumentError::InvalidValue {
                field: "behaviors",
                reason: "behavior id, name, trigger, and action must not be empty".to_owned(),
            });
        }
        let before = self.node(id)?.behaviors.clone();
        if before == behaviors {
            return Ok(());
        }
        self.doc.node_mut(id)?.behaviors = behaviors.clone();
        self.record_field(
            id,
            NodeField::Behaviors(before),
            NodeField::Behaviors(behaviors),
        )
    }
}

impl Document {
    /// Replaces node behaviors and commits the transaction.
    pub fn set_behaviors(
        &mut self,
        id: NodeId,
        behaviors: Vec<Behavior>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_behaviors(id, behaviors)?;
        tx.commit()
    }
}
